//! Reference colour matching. Previews of the references and targets are
//! measured locally in Oklab (from sRGB). Exposure and contrast come from
//! laying the target's lightness profile over the reference's, per hue, where
//! only what both show counts, whatever the framing; cast and saturation from
//! a weighted fit over the colour classes both images share once lightness
//! agrees. Targets move with a few global Develop sliders in a
//! short closed loop that re-measures after every write, caps the total
//! change and never keeps a step that measured worse. No image leaves the
//! companion.
use crate::{comparison, config, contact_sheet, jobs::Jobs};
use anyhow::{Context, Result, bail, ensure};
use image::RgbImage;
use serde_json::{Map, Value, json};
use std::{
    path::Path,
    sync::{Arc, OnceLock},
    time::Duration,
};

pub(crate) const MAX_TARGETS: usize = 20;
const MAX_REFS: usize = 5;
/// Writes per photo in the loop; a final restore of the best state may add one.
pub(crate) const ROUNDS: usize = 3;
/// Long edge of the measured image. Statistics, not detail, are needed.
const EDGE: u32 = 256;
/// Requested preview edge. The cache serves its smallest level at least this
/// large and the SDK thumbnail is cheaper the smaller it is, so asking for the
/// measured size costs nothing in source quality (the plugin's minimum is 256).
const PREVIEW: u32 = EDGE;
/// Concurrent first-preview fetches; the plugin itself queues at most five thumbnails.
const PREFETCH: usize = 4;
/// Back-off between re-fetches when a preview after a write shows no response:
/// at most 2.25 s of waiting per write.
const STALE_WAIT_MS: [u64; 4] = [150, 300, 600, 1200];
/// Temperature below this is the relative scale of rendered files, at or above it
/// Kelvin (raw). Same cutoff as the plugin's validator (Validate.lua, INVALID_WHITE_BALANCE).
const KELVIN_MIN: f64 = 1000.0;
/// Colour classes: near-neutral pixels (chroma below NEUTRAL_C) in three
/// lightness zones, chromatic pixels in seven Oklab hue bins. Bin edges in
/// degrees: red/pink 345-40, orange (skin, warm rock, sand) 40-85, yellow
/// 85-125, green (foliage) 125-175, cyan 175-230, blue (sky, water) 230-290,
/// purple/magenta 290-345.
const CLASSES: usize = 10;
const NEUTRAL: usize = 3;
const NEUTRAL_C: f32 = 5.0;
const ZONES: [f32; 2] = [35.0, 70.0];
const HUE_EDGES: [f32; 7] = [40.0, 85.0, 125.0, 175.0, 230.0, 290.0, 345.0];
/// A class takes part when it holds at least this share of both images.
const MIN_SHARE: f64 = 0.03;
/// Below this coverage (sum of matched weights) the images show different
/// things; a match would be guesswork and nothing is written.
const MIN_COVERAGE: f64 = 0.35;

fn slots() -> &'static Arc<tokio::sync::Semaphore> {
    static S: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    S.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(1)))
}

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}
fn len(v: [f64; 2]) -> f64 {
    v[0].hypot(v[1])
}

/// One colour class: share of the colour-valid pixels, mean lightness, mean
/// (a, b) and mean chroma, all Oklab x100. Hue classes also keep `hc`, the
/// mean chroma per unit lightness of every pixel of that hue with chroma of
/// at least HUE_MIN_C from the neutral balance, near-neutral ones included: membership then barely
/// changes with saturation, and a muted picture reads as lower `hc` rather
/// than as fewer coloured pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Class {
    share: f64,
    l: f64,
    ab: [f64; 2],
    c: f64,
    hc: f64,
}

/// Lightness resolution of the measurement: one Oklab L unit per bin.
const BINS: usize = 100;
/// Hue groups: every near-neutral pixel, then the seven hue bins.
const GROUPS: usize = CLASSES - NEUTRAL + 1;

/// What one image measures: per hue group and unit of lightness the pixel
/// share with its sums of L, a, b and chroma, and `hc` per hue class. The
/// near-neutral lightness zones are cut only when two images are compared,
/// after their lightness is aligned (see `align`): an absolute zone edge
/// would put the same sky into different zones of a darker and a brighter
/// picture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stats {
    bins: Vec<[f64; 5]>,
    hc: [f64; CLASSES],
    /// Share of all pixels blown to white: no colour, but known to be bright.
    blown: f64,
}
impl Default for Stats {
    fn default() -> Self {
        Stats {
            bins: vec![[0.0; 5]; GROUPS * BINS],
            hc: [0.0; CLASSES],
            blown: 0.0,
        }
    }
}

/// A global lightness change in log space: exposure (a gain) is the offset `e`,
/// contrast (a power around mid grey) the slope `k`. Oklab L is close to the
/// cube root of luminance, so one stop is `e` = ln 2 / 3.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Tone {
    e: f64,
    k: f64,
}
impl Tone {
    fn map(self, l: f64) -> f64 {
        let l = l.max(1.0);
        l * (self.e + self.k * (l / 50.0).ln()).exp()
    }
}

impl Stats {
    /// The ten classes, with the near-neutral zones cut on lightness after `tone`.
    fn classes(&self, tone: Tone) -> [Class; CLASSES] {
        let mut sums = [[0f64; 5]; CLASSES];
        for (i, b) in self.bins.iter().enumerate() {
            if b[0] <= 0.0 {
                continue;
            }
            let class = match i / BINS {
                0 => {
                    let l = tone.map(b[1] / b[0]);
                    ZONES.iter().position(|&z| l < f64::from(z)).unwrap_or(2)
                }
                g => NEUTRAL + g - 1,
            };
            for (s, v) in sums[class].iter_mut().zip(b) {
                *s += v;
            }
        }
        std::array::from_fn(|i| {
            let s = sums[i];
            let n = if s[0] > 0.0 { s[0] } else { 1.0 };
            Class {
                share: s[0],
                l: s[1] / n,
                ab: [s[2] / n, s[3] / n],
                c: s[4] / n,
                hc: self.hc[i],
            }
        })
    }
    /// Lightness profile per hue group, softened so that single bins do not
    /// decide. Blown pixels count as the brightest neutrals: left out, an
    /// overexposed picture would be matched on what remains and brightened.
    fn profile(&self) -> Vec<f64> {
        // A bell two lightness units wide (sigma), cut at three sigma.
        let bell: [f64; 13] = std::array::from_fn(|j| (-0.125 * (j as f64 - 6.0).powi(2)).exp());
        let sum = bell.iter().sum::<f64>();
        let mut out = vec![0.0; GROUPS * BINS];
        out[BINS - 1] = self.blown;
        for g in 0..GROUPS {
            for i in 0..BINS {
                let n = self.bins[g * BINS + i][0] * (1.0 - self.blown);
                if n > 0.0 {
                    for (j, k) in bell.iter().enumerate() {
                        let at = (i + j).saturating_sub(6).min(BINS - 1);
                        out[g * BINS + at] += n * k / sum;
                    }
                }
            }
        }
        out
    }
}

fn srgb_lut() -> &'static [f64; 256] {
    static L: OnceLock<[f64; 256]> = OnceLock::new();
    L.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f64 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    })
}

/// Linear sRGB to Oklab (Björn Ottosson's published matrices).
pub(crate) fn oklab(r: f64, g: f64, b: f64) -> [f64; 3] {
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    ]
}

const HUE_MIN_C: f32 = 1.5;
pub(crate) fn class_of(l: f32, a: f32, b: f32) -> usize {
    if a.hypot(b) < NEUTRAL_C {
        return ZONES.iter().position(|&z| l < z).unwrap_or(2);
    }
    hue_class(a, b)
}
fn hue_class(a: f32, b: f32) -> usize {
    let h = b.atan2(a).to_degrees().rem_euclid(360.0);
    match HUE_EDGES.iter().position(|&e| h < e) {
        Some(0) | None => NEUTRAL,
        Some(i) => NEUTRAL + i,
    }
}

pub(crate) fn measure(img: &RgbImage) -> Stats {
    let (w0, h0) = img.dimensions();
    let small;
    let img = if w0.max(h0) > EDGE {
        let s = f64::from(EDGE) / f64::from(w0.max(h0));
        small = crate::analysis::shrink(
            img,
            ((f64::from(w0) * s).round() as u32).max(1),
            ((f64::from(h0) * s).round() as u32).max(1),
        );
        &small
    } else {
        img
    };
    let lut = srgb_lut();
    let mut out = Stats::default();
    let mut hue = [[0f64; 2]; CLASSES];
    let mut pixels = Vec::with_capacity(img.len() / 3);
    let (mut total, mut neutral, mut blown) = (0f64, [0f64; 3], 0f64);
    for p in img.pixels() {
        // Clipped pixels carry no colour information.
        if p.0.iter().any(|&c| c >= 250) {
            blown += 1.0;
            continue;
        }
        if p.0.iter().all(|&c| c <= 4) {
            continue;
        }
        let lab = oklab(lut[p[0] as usize], lut[p[1] as usize], lut[p[2] as usize]);
        let (l, a, b) = (lab[0] * 100.0, lab[1] * 100.0, lab[2] * 100.0);
        let group = class_of(l as f32, a as f32, b as f32).saturating_sub(NEUTRAL - 1);
        if group == 0 {
            neutral = [neutral[0] + 1.0, neutral[1] + a, neutral[2] + b];
        }
        let bin = &mut out.bins[group * BINS + (l as usize).min(BINS - 1)];
        for (s, v) in bin.iter_mut().zip([1.0, l, a, b, a.hypot(b)]) {
            *s += v;
        }
        total += 1.0;
        pixels.push([l, a, b]);
    }
    for v in out.bins.iter_mut().flatten() {
        *v /= total.max(1.0);
    }
    // Chroma of each hue measured from the neutral balance, so a cast does
    // not read as saturation.
    let balance = [
        neutral[1] / neutral[0].max(1.0),
        neutral[2] / neutral[0].max(1.0),
    ];
    for [l, a, b] in pixels {
        let (a, b) = (a - balance[0], b - balance[1]);
        if a.hypot(b) >= f64::from(HUE_MIN_C) {
            let h = &mut hue[hue_class(a as f32, b as f32)];
            h[0] += 1.0;
            h[1] += a.hypot(b) * 50.0 / l.max(1.0);
        }
    }
    out.hc = std::array::from_fn(|i| hue[i][1] / hue[i][0].max(1.0));
    out.blown = blown / (total + blown).max(1.0);
    out
}

/// Several references: every share and sum averaged, `hc` weighted by the hue's share.
pub(crate) fn combine(all: &[Stats]) -> Stats {
    let n = all.len().max(1) as f64;
    let mut out = Stats::default();
    let mut hw = [0f64; CLASSES];
    for s in all {
        for (o, b) in out.bins.iter_mut().zip(&s.bins) {
            for (o, v) in o.iter_mut().zip(b) {
                *o += v / n;
            }
        }
        out.blown += s.blown / n;
        for (i, (hc, w)) in out.hc.iter_mut().zip(&mut hw).enumerate().skip(NEUTRAL) {
            let g = (i - NEUTRAL + 1) * BINS;
            let share = s.bins[g..g + BINS].iter().map(|b| b[0]).sum::<f64>();
            *hc += share * s.hc[i];
            *w += share;
        }
    }
    for (hc, w) in out.hc.iter_mut().zip(hw) {
        *hc /= w.max(1e-12);
    }
    out
}

/// The reference as every target is compared with it.
pub(crate) struct Reference {
    cls: [Class; CLASSES],
    profile: Vec<f64>,
}
impl Reference {
    pub(crate) fn new(stats: &Stats) -> Self {
        Reference {
            cls: stats.classes(Tone::default()),
            profile: stats.profile(),
        }
    }
}

/// Largest lightness change looked for: two stops, and the slope a capped
/// Contrast can reach.
const MAX_E: f64 = 0.46;
const MAX_K: f64 = 0.25;
/// Overlap a change must win per unit of `e` and `k`. Exposure is the cheaper
/// reading, so a picture with one dominant tone is matched by exposure and
/// contrast is touched only when exposure cannot explain the difference; a
/// change that wins less than this stays exactly zero.
const E_PRICE: f64 = 0.3;
const K_PRICE: f64 = 0.4;

/// How much of the target's lightness profile, after `tone`, lies under the
/// reference's: half counted per hue group (like with like), half over all
/// pixels (so a cast that moves pixels between groups does not hide them).
/// Taking the smaller share per bin is what makes this indifferent to framing:
/// a region that fills more of one picture than of the other still overlaps
/// where its tone agrees.
fn overlap(target: &[(usize, f64)], reference: &[f64], tone: Tone) -> f64 {
    let mut warped = vec![0f64; (GROUPS + 1) * BINS];
    for &(at, n) in target {
        let (g, i) = (at / BINS, at % BINS);
        let to = (tone.map(i as f64 + 0.5) - 0.5).clamp(0.0, BINS as f64 - 1.001);
        let (j, f) = (to as usize, to.fract());
        for row in [g, GROUPS] {
            warped[row * BINS + j] += n * (1.0 - f);
            warped[row * BINS + j + 1] += n * f;
        }
    }
    let (groups, all) = warped.split_at(GROUPS * BINS);
    let like = groups.iter().zip(reference).map(|(w, r)| w.min(*r));
    let any = (0..BINS).map(|i| {
        let r = (0..GROUPS).map(|g| reference[g * BINS + i]).sum::<f64>();
        all[i].min(r)
    });
    (like.sum::<f64>() + any.sum::<f64>()) / 2.0
}

/// The lightness change that brings the target's profile over the reference's,
/// and the overlap it reaches: the best overlap after paying for the size of
/// the change.
pub(crate) fn align(target: &Stats, reference: &Reference) -> (Tone, f64) {
    let profile = target
        .profile()
        .into_iter()
        .enumerate()
        .filter(|(_, n)| *n > 0.0)
        .collect::<Vec<_>>();
    let score = |t: Tone| {
        overlap(&profile, &reference.profile, t) - E_PRICE * t.e.abs() - K_PRICE * t.k.abs()
    };
    let mut best = (score(Tone::default()), Tone::default());
    // The whole range coarsely (other answers can score nearly as well far
    // away), then twice finer around the best. Ties keep the smaller change.
    for (de, dk, ne, nk) in [
        (MAX_E / 23.0, MAX_K / 5.0, 23, 5),
        (0.005, 0.0125, 4, 4),
        (0.001, 0.0025, 4, 4),
    ] {
        let centre = if ne > 4 { Tone::default() } else { best.1 };
        for i in -ne..=ne {
            for j in -nk..=nk {
                let t = Tone {
                    e: (centre.e + de * f64::from(i)).clamp(-MAX_E, MAX_E),
                    k: (centre.k + dk * f64::from(j)).clamp(-MAX_K, MAX_K),
                };
                let s = score(t);
                if s > best.0 + 1e-9 {
                    best = (s, t);
                }
            }
        }
    }
    (best.1, overlap(&profile, &reference.profile, best.1))
}

/// Matched classes and their weights: the smaller share, where both hold at least MIN_SHARE.
fn weights(target: &[Class; CLASSES], reference: &[Class; CLASSES]) -> [f64; CLASSES] {
    std::array::from_fn(|i| {
        let (t, r) = (target[i].share, reference[i].share);
        if t >= MIN_SHARE && r >= MIN_SHARE {
            t.min(r)
        } else {
            0.0
        }
    })
}

/// How the target must change to reach the reference, Oklab x100: lightness
/// `ln L + e + k ln(L / 50)` from aligning the lightness profiles, colour
/// `(1 + s) ab + shift` fitted over the classes both share once lightness is aligned.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Model {
    e: f64,
    k: f64,
    shift: [f64; 2],
    s: f64,
    /// What would remain after the ideal slider change: differences between
    /// classes that global sliders cannot move.
    rest: f64,
    /// Share of the lightness profiles that agree once aligned.
    overlap: f64,
}
impl Model {
    /// This model less `share` of another: the change still asked for when
    /// only part of the first difference is wanted (strength below 100).
    fn less(mut self, o: &Model, share: f64) -> Model {
        self.e -= share * o.e;
        self.k -= share * o.k;
        self.s -= share * o.s;
        self.shift = [
            self.shift[0] - share * o.shift[0],
            self.shift[1] - share * o.shift[1],
        ];
        self
    }
}

/// Colour per unit lightness (scaled to L 50): Oklab chroma shrinks with
/// lightness, so exposure alone must not read as a saturation change.
fn per_l(c: &Class, j: usize) -> f64 {
    c.ab[j] * 50.0 / c.l.max(1.0)
}

/// The model, the target's classes after alignment and the weights. `w` is
/// fixed after the first frame of a photo.
pub(crate) fn fit(
    target: &Stats,
    reference: &Reference,
    w: Option<&[f64; CLASSES]>,
) -> (Model, [Class; CLASSES], [f64; CLASSES]) {
    let (tone, overlap) = align(target, reference);
    let t = target.classes(tone);
    let g = &reference.cls;
    let w = w.copied().unwrap_or_else(|| weights(&t, g));
    // A class that emptied out (pixels moved to another class) drops out this round.
    let used = (0..CLASSES)
        .filter(|&i| w[i] > 0.0 && t[i].share > 0.0)
        .collect::<Vec<_>>();
    let sw = used.iter().map(|&i| w[i]).sum::<f64>();
    if sw <= 0.0 {
        let model = Model {
            overlap,
            ..Model::default()
        };
        return (model, t, w);
    }
    let avg = |f: &dyn Fn(usize) -> f64| used.iter().map(|&i| w[i] * f(i)).sum::<f64>() / sw;
    let (da, db) = (
        |i: usize| per_l(&g[i], 0) - per_l(&t[i], 0),
        |i: usize| per_l(&g[i], 1) - per_l(&t[i], 1),
    );
    // Saturation from the hue classes' chroma ratio (see `Class::hc`), then the
    // cast as what remains: ab_goal = (1 + s) ab + shift.
    let hues = used
        .iter()
        .filter(|&&i| i >= NEUTRAL && t[i].hc > 0.5 && g[i].hc > 0.5)
        .collect::<Vec<_>>();
    let hw = hues.iter().map(|&&i| w[i]).sum::<f64>();
    let s = if hw > 0.0 {
        hues.iter()
            .map(|&&i| w[i] * (g[i].hc / t[i].hc - 1.0))
            .sum::<f64>()
            / hw
    } else {
        0.0
    };
    let shift = [
        avg(&|i| da(i) - s * per_l(&t[i], 0)),
        avg(&|i| db(i) - s * per_l(&t[i], 1)),
    ];
    let rest = avg(&|i| {
        let off = |j: usize| per_l(&g[i], j) - (1.0 + s) * per_l(&t[i], j) - shift[j];
        (g[i].l - tone.map(t[i].l)).powi(2) + off(0).powi(2) + off(1).powi(2)
    })
    .sqrt();
    let model = Model {
        e: tone.e,
        k: tone.k,
        shift,
        s,
        rest,
        overlap,
    };
    (model, t, w)
}

/// The loop's measure: the weighted RMS change, over the matched classes, that
/// the model still asks of the target (lightness and colour, Oklab x100).
fn cost(m: &Model, t: &[Class; CLASSES], w: &[f64; CLASSES]) -> f64 {
    let (mut sum, mut sw) = (0.0, 0.0);
    for i in (0..CLASSES).filter(|&i| w[i] > 0.0 && t[i].share > 0.0) {
        let tone = Tone { e: m.e, k: m.k };
        let colour = |j: usize| m.s * per_l(&t[i], j) + m.shift[j];
        sum += w[i] * ((tone.map(t[i].l) - t[i].l).powi(2) + colour(0).powi(2) + colour(1).powi(2));
        sw += w[i];
    }
    (sum / sw.max(1e-12)).sqrt()
}

/// A plain slider: Develop key (Vibrance/Saturation chosen per photo), dead band
/// on its residual, largest step per round, smallest change to learn from,
/// symmetric range, stored precision, and the largest total change per match
/// (Temperature: relative units; Kelvin uses 15% of the starting mired).
struct Slider {
    key: &'static str,
    band: f64,
    step: f64,
    learn: f64,
    range: f64,
    unit: f64,
    cap: f64,
}
#[rustfmt::skip]
const SLIDERS: [Slider; 5] = [
    Slider { key: "Exposure2012", band: 0.8, step: 1.0, learn: 0.05, range: 5.0, unit: 0.05, cap: 1.0 },
    Slider { key: "Contrast2012", band: 2.0, step: 30.0, learn: 3.0, range: 100.0, unit: 1.0, cap: 30.0 },
    Slider { key: "Temperature", band: 1.0, step: 15.0, learn: 2.0, range: 100.0, unit: 1.0, cap: 15.0 },
    Slider { key: "Tint", band: 1.0, step: 15.0, learn: 2.0, range: 150.0, unit: 1.0, cap: 15.0 },
    Slider { key: "Saturation", band: 1.0, step: 25.0, learn: 2.0, range: 100.0, unit: 1.0, cap: 25.0 },
];
const TEMP: usize = 2;
const SAT: usize = 4;
const KELVIN_CAP: f64 = 0.15;
/// Written values are coarse on purpose: steps finer than these only chase
/// preview noise and make repeated runs disagree.
const KELVIN_STEP: f64 = 50.0;
/// A step is kept when it lowers the cost by more than NOISE_MULT times the
/// measured preview noise (cost spread of two frames of the unchanged photo),
/// bounded to ACCEPT_MIN..ACCEPT_MAX.
const ACCEPT_MIN: f64 = 0.3;
const NOISE_MULT: f64 = 3.0;
/// One pair of frames can overstate the noise: a drop this large is always kept.
const ACCEPT_MAX: f64 = 0.5;

/// Residual per slider, current minus goal, each growing with its slider:
/// lightness change at L 50 (50 e), contrast (50 k),
/// b (blue-yellow), a (green-magenta), chroma change (s x mean chroma).
fn residual(m: &Model, chroma: f64) -> [f64; 5] {
    [
        -50.0 * m.e,
        -50.0 * m.k,
        -m.shift[1],
        -m.shift[0],
        -m.s * chroma,
    ]
}
fn close(r: &[f64; 5]) -> bool {
    r[0].abs() < 1.5 && r[1].abs() < 3.0 && len([r[2], r[3]]) < 1.0 && r[4].abs() < 1.0
}
fn public(r: &[f64; 5], coverage: f64) -> Value {
    json!({"tone":r1(r[0]),"contrast":r1(r[1]),"color":r1(len([r[2], r[3]])),"sat":r1(r[4]),"coverage":(coverage*100.0).round()/100.0})
}

/// Control state of the five sliders; `s[TEMP]` is the relative value, or minus
/// mired for Kelvin, so larger is warmer either way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Controls {
    s: [f64; 5],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Mapping {
    kelvin: bool,
    /// Vibrance when saturation must rise (protects skin), Saturation when it must fall.
    vibrance: bool,
}

impl Mapping {
    pub(crate) const fn new(kelvin: bool, vibrance: bool) -> Self {
        Mapping { kelvin, vibrance }
    }
    fn key(&self, i: usize) -> &'static str {
        if i == SAT && self.vibrance {
            "Vibrance"
        } else {
            SLIDERS[i].key
        }
    }
    pub(crate) fn read(&self, s: &Value) -> Controls {
        let n = |k: &str| s[k].as_f64().unwrap_or(0.0);
        Controls {
            s: std::array::from_fn(|i| {
                let v = n(self.key(i));
                if i == TEMP && self.kelvin {
                    -1e6 / v.max(KELVIN_MIN)
                } else {
                    v
                }
            }),
        }
    }
    /// Values as Lightroom stores them, clamped to each key's range.
    fn values(&self, u: &Controls) -> Map<String, Value> {
        SLIDERS
            .iter()
            .enumerate()
            .map(|(i, sl)| {
                let v = if i == TEMP && self.kelvin {
                    ((-1e6 / u.s[i].min(-20.0)).clamp(2000.0, 50000.0) / KELVIN_STEP).round()
                        * KELVIN_STEP
                } else {
                    ((u.s[i].clamp(-sl.range, sl.range) / sl.unit).round() * sl.unit * 100.0)
                        .round()
                        / 100.0
                };
                (self.key(i).to_owned(), json!(v))
            })
            .collect()
    }
    /// Controls after a round trip through stored values (what Lightroom will hold).
    pub(crate) fn quantize(&self, u: &Controls) -> Controls {
        self.read(&Value::Object(self.values(u)))
    }
    /// Keys whose stored value differs from `base`, with the new value.
    /// Keys whose new value differs from what `base` rounds to, with the new
    /// value. A key the loop left alone is never written, however `base` was rounded.
    pub(crate) fn diff(&self, u: &Controls, base: &Value) -> Map<String, Value> {
        let old = self.values(&self.quantize(&self.read(base)));
        self.values(u)
            .into_iter()
            .filter(|(k, v)| v.as_f64() != old[k.as_str()].as_f64())
            .collect()
    }
}

pub(crate) struct Loop {
    pub(crate) map: Mapping,
    reference: Reference,
    /// The first model and the share of it that is to stay (1 - strength).
    first: Model,
    keep: f64,
    w: [f64; CLASSES],
    pub(crate) coverage: f64,
    /// Mean chroma of the matched chromatic classes, for the saturation residual.
    chroma: f64,
    prior: [f64; 5],
    gains: [f64; 5],
    caps: [f64; 5],
    pub(crate) capped: [bool; 5],
    /// Caps are measured from here: the photo before the first of repeated matches.
    pub(crate) origin: Controls,
    pub(crate) best: Controls,
    best_r: [f64; 5],
    pub(crate) best_cost: f64,
    pub(crate) current: Controls,
    pending: Option<Controls>,
    damp: f64,
    pub(crate) writes: usize,
    pub(crate) rejected: usize,
    pub(crate) trace: Vec<f64>,
    /// Cost spread between two frames of the same state.
    pub(crate) noise: f64,
    /// Residual spread per slider between the same two frames.
    jitter: [f64; 5],
    rest: f64,
}

impl Loop {
    pub(crate) fn new(reference: &Stats, m0: &Stats, settings: &Value, strength: f64) -> Self {
        let reference = Reference::new(reference);
        let (first, cls, w) = fit(m0, &reference, None);
        let keep = 1.0 - strength;
        // Shared classes whose tones cannot be brought together do not count.
        let coverage = w.iter().sum::<f64>().min(first.overlap);
        let chroma = ((NEUTRAL..CLASSES).map(|i| w[i] * cls[i].c).sum::<f64>()
            / w[NEUTRAL..].iter().sum::<f64>().max(1e-12))
        .max(5.0);
        let model = first.less(&first, keep);
        let start_cost = cost(&model, &cls, &w);
        let kelvin = settings["Temperature"]
            .as_f64()
            .is_some_and(|t| t >= KELVIN_MIN);
        let map = Mapping::new(kelvin, model.s > 0.0);
        let start = map.quantize(&map.read(settings));
        // Rough priors (residual units per slider unit); the loop learns each photo's response.
        let prior = [
            50.0 * std::f64::consts::LN_2 / 3.0,
            0.3,
            0.06,
            0.05,
            chroma * if map.vibrance { 0.007 } else { 0.01 },
        ];
        let mut caps = SLIDERS.map(|s| s.cap);
        if kelvin {
            caps[TEMP] = KELVIN_CAP * start.s[TEMP].abs();
        }
        Loop {
            map,
            reference,
            first,
            keep,
            w,
            coverage,
            chroma,
            prior,
            gains: prior,
            caps,
            capped: [false; 5],
            origin: start,
            best: start,
            best_r: residual(&model, chroma),
            best_cost: start_cost,
            current: start,
            pending: None,
            damp: 1.0,
            writes: 0,
            rejected: 0,
            trace: vec![start_cost],
            noise: 0.0,
            jitter: [0.0; 5],
            rest: first.rest,
        }
    }
    pub(crate) fn residual(&self) -> [f64; 5] {
        self.best_r
    }
    /// Measure caps from earlier values (a repeat of a match on the same photo).
    pub(crate) fn anchored(mut self, origin: &Value) -> Self {
        self.origin = self.map.quantize(&self.map.read(origin));
        if self.map.kelvin {
            self.caps[TEMP] = KELVIN_CAP * self.origin.s[TEMP].abs();
        }
        self
    }
    /// A second frame of the unchanged photo: the noise floor, and a start
    /// measured from both frames (built again from their average).
    pub(crate) fn with_second(
        reference: &Stats,
        m0: &Stats,
        m1: &Stats,
        settings: &Value,
        strength: f64,
    ) -> Self {
        let one = Loop::new(reference, m0, settings, strength);
        let (r1, c1) = one.assess(m1);
        let mut lp = Loop::new(
            reference,
            &combine(&[m0.clone(), m1.clone()]),
            settings,
            strength,
        );
        lp.noise = (c1 - one.best_cost).abs();
        lp.jitter = std::array::from_fn(|i| (r1[i] - one.best_r[i]).abs());
        lp
    }
    /// Whether a measured cost is a real improvement over the best, not noise.
    pub(crate) fn gains_enough(&self, cost: f64) -> bool {
        cost < self.best_cost - (NOISE_MULT * self.noise).clamp(ACCEPT_MIN, ACCEPT_MAX)
    }
    fn assess(&self, m: &Stats) -> ([f64; 5], f64) {
        let (model, cls, _) = fit(m, &self.reference, Some(&self.w));
        let model = model.less(&self.first, self.keep);
        (residual(&model, self.chroma), cost(&model, &cls, &self.w))
    }
    /// The next controls to write, from the best state so far; None to stop.
    pub(crate) fn plan(&mut self) -> Option<Controls> {
        // A first write that measured no better ends the match (the driver restores).
        if self.writes >= ROUNDS
            || close(&self.best_r)
            || self.damp < 0.2
            || (self.writes == 1 && self.rejected == 1)
        {
            return None;
        }
        let (g, k, b, r) = (self.gains, self.damp, self.best, self.best_r);
        let mut s = b.s;
        for (i, sl) in SLIDERS.iter().enumerate() {
            // Dead bands keep keys that already match untouched.
            if r[i].abs() < sl.band.max(NOISE_MULT * self.jitter[i]) {
                continue;
            }
            let want = b.s[i] + (-r[i] / g[i] * k).clamp(-sl.step, sl.step);
            let (lo, hi) = (
                self.origin.s[i] - self.caps[i],
                self.origin.s[i] + self.caps[i],
            );
            if want < lo || want > hi {
                self.capped[i] = true;
            }
            s[i] = want.clamp(lo, hi);
        }
        let next = self.map.quantize(&Controls { s });
        if next == self.best {
            return None;
        }
        self.pending = Some(next);
        Some(next)
    }
    /// Whether a preview shows the planned change. Byte inequality is no proof:
    /// a frame from another source can still hold the old pixels. A planned
    /// change predicted to move a residual by 0.5 or more must move it by at
    /// least 15% of that, in some control, for the frame to count as new.
    pub(crate) fn responded(&self, m: &Stats) -> bool {
        let Some(u) = self.pending else { return true };
        let (now, _) = self.assess(m);
        let moves = (0..5).map(|i| {
            let predicted = self.gains[i] * (u.s[i] - self.best.s[i]);
            (predicted.abs(), (now[i] - self.best_r[i]).abs())
        });
        let meaningful = moves.filter(|(p, _)| *p >= 0.5).collect::<Vec<_>>();
        meaningful.is_empty() || meaningful.iter().any(|(p, seen)| *seen >= 0.15 * p)
    }
    /// Record the measurement of the state written from the last plan.
    pub(crate) fn observe(&mut self, m: &Stats) {
        let Some(u) = self.pending.take() else { return };
        self.writes += 1;
        self.current = u;
        let (now, cost) = self.assess(m);
        for (i, sl) in SLIDERS.iter().enumerate() {
            let (du, dm) = (u.s[i] - self.best.s[i], now[i] - self.best_r[i]);
            if du.abs() >= sl.learn {
                let g = dm / du;
                self.gains[i] = if g > 0.0 && dm.abs() > 0.3 {
                    g.clamp(self.prior[i] / 5.0, self.prior[i] * 5.0)
                } else {
                    // No or wrong-way response: be more careful with this control.
                    (self.gains[i] * 2.0).min(self.prior[i] * 5.0)
                };
            }
        }
        self.trace.push(cost);
        if self.gains_enough(cost) {
            self.best = u;
            self.best_r = now;
            self.best_cost = cost;
            self.damp = 1.0;
        } else {
            self.rejected += 1;
            self.damp *= 0.5;
        }
    }
    /// Keys whose cap bound and that ended at the cap.
    fn capped_keys(&self) -> Vec<&'static str> {
        (0..5)
            .filter(|&i| {
                self.capped[i]
                    && ((self.best.s[i] - self.origin.s[i]).abs() - self.caps[i]).abs()
                        <= SLIDERS[i].unit.max(self.caps[i] * 0.02)
            })
            .map(|i| self.map.key(i))
            .collect()
    }
    /// Why a match deserves a look, or must not be written.
    fn unreliable(&self) -> Option<&'static str> {
        if self.coverage < MIN_COVERAGE {
            Some("content_differs")
        } else if self.w[..NEUTRAL].iter().all(|&w| w == 0.0) {
            Some("no_neutrals")
        } else {
            None
        }
    }
}

fn stats_json(s: &Stats) -> Value {
    json!(
        s.classes(Tone::default())
            .iter()
            .map(|c| json!([
                (c.share * 1000.0).round() / 10.0,
                r1(c.l),
                r1(c.ab[0]),
                r1(c.ab[1])
            ]))
            .collect::<Vec<_>>()
    )
}

/// Decode a caller's reference JPEG. The path is already inside allowed roots.
pub(crate) fn read_reference(path: &Path) -> Result<RgbImage> {
    let shown = path.display();
    let meta = std::fs::metadata(path).with_context(|| format!("REFERENCE_UNREADABLE: {shown}"))?;
    ensure!(
        meta.is_file(),
        "REFERENCE_UNREADABLE: {shown} is not a file"
    );
    ensure!(
        meta.len() <= crate::thumbnail::MAX_INPUT,
        "REFERENCE_TOO_LARGE: {shown} exceeds 40 MiB"
    );
    let bytes = std::fs::read(path).with_context(|| format!("REFERENCE_UNREADABLE: {shown}"))?;
    ensure!(
        bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        "REFERENCE_NOT_JPEG: {shown} is not a JPEG; export the reference as JPEG"
    );
    contact_sheet::decode_profiled(&bytes)
        .and_then(|(p, icc)| contact_sheet::convert_profile(p, icc, true))
        .with_context(|| format!("REFERENCE_UNREADABLE: {shown} could not be decoded as JPEG"))
}

struct Fetched {
    photo_ref: String,
    stats: Stats,
    settings: Value,
    hash: String,
}

/// One preview with its paired settings, measured. With `unless` set to the
/// previous hash, unchanged bytes return None before any decoding.
async fn fetch(
    jobs: &Jobs,
    catalog: &Value,
    photo: &str,
    unless: Option<&str>,
) -> Result<Option<Fetched>> {
    let mut v = crate::preview_cache::race_call(
        jobs,
        "_comparison_preview",
        json!({"catalog_id":catalog,"photo_id":photo,"size":PREVIEW,"mode":"auto"}),
        90,
    )
    .await?;
    let bytes = comparison::reply_jpeg(&v, false)?;
    let hash = comparison::hash(&bytes);
    if unless == Some(hash.as_str()) {
        return Ok(None);
    }
    let photo_ref = v["photo_ref"]
        .as_str()
        .context("Missing photo_ref")?
        .to_owned();
    let settings = v["settings"].take();
    ensure!(settings.is_object(), "Missing Develop settings");
    let (width, height) = (v["width"].take(), v["height"].take());
    let stats = tokio::task::spawn_blocking(move || -> Result<Stats> {
        let (pixels, icc) = contact_sheet::decode_profiled(&bytes)?;
        comparison::check_dimensions(&pixels, PREVIEW, &width, &height)?;
        Ok(measure(&contact_sheet::convert_profile(pixels, icc, true)?))
    })
    .await??;
    Ok(Some(Fetched {
        photo_ref,
        stats,
        settings,
        hash,
    }))
}

/// First previews of many photos, at most PREFETCH at a time, in input order.
async fn fetch_all(jobs: &Jobs, catalog: &Value, photos: &[String]) -> Vec<Result<Fetched>> {
    let gate = Arc::new(tokio::sync::Semaphore::new(PREFETCH));
    let mut set = tokio::task::JoinSet::new();
    for (i, photo) in photos.iter().enumerate() {
        let (jobs, catalog, photo, gate) =
            (jobs.clone(), catalog.clone(), photo.clone(), gate.clone());
        set.spawn(async move {
            let _slot = gate.acquire_owned().await;
            let got = fetch(&jobs, &catalog, &photo, None).await;
            (i, got.and_then(|f| f.context("preview missing")))
        });
    }
    let mut out = (0..photos.len())
        .map(|_| Err(anyhow::anyhow!("PREVIEW_FAILED: fetch did not finish")))
        .collect::<Vec<_>>();
    while let Some(done) = set.join_next().await {
        if let Ok((i, got)) = done {
            out[i] = got;
        }
    }
    out
}

async fn write(
    jobs: &Jobs,
    catalog: &Value,
    photo: &str,
    settings: Map<String, Value>,
    safety: Map<String, Value>,
) -> Result<()> {
    let mut args = json!({"catalog_id":catalog,"photo_id":photo,"settings":settings});
    for (k, v) in safety {
        args[k] = v;
    }
    let result = jobs.bridge.call("set_develop_settings", args).await?;
    if result["state"] != "completed" {
        bail!(
            "WRITE_UNCERTAIN: {}; inspect the photo before retrying",
            result["error"].as_str().unwrap_or("write not completed")
        );
    }
    Ok(())
}

/// Readback holds what was written (Lightroom may round).
fn holds(settings: &Value, wanted: &Map<String, Value>) -> bool {
    wanted.iter().all(|(k, v)| {
        let (a, b) = (settings[k.as_str()].as_f64(), v.as_f64());
        matches!((a, b), (Some(a), Some(b)) if (a - b).abs() < 0.011)
    })
}

/// Safety for writes after the first: no second snapshot, and the keys about
/// to change must still hold their last readback (catches concurrent edits).
fn guard(settings: &Value, keys: &Map<String, Value>) -> Map<String, Value> {
    let expected = keys
        .keys()
        .map(|k| (k.clone(), settings[k.as_str()].clone()))
        .collect::<Map<_, _>>();
    Map::from_iter([
        ("snapshot".into(), json!(false)),
        ("expected_settings".into(), Value::Object(expected)),
    ])
}

struct Options {
    strength: f64,
    suggest: bool,
    detail: bool,
    /// Caller's safety for the first write: snapshot (omitted follows
    /// edit_preferences) and expected_settings.
    first: Map<String, Value>,
}

/// Settings this tool may change, as remembered between calls.
const ANCHOR_KEYS: [&str; 6] = [
    "Exposure2012",
    "Contrast2012",
    "Temperature",
    "Tint",
    "Vibrance",
    "Saturation",
];
/// Most photos remembered; the oldest is forgotten first.
const ANCHOR_LIMIT: usize = 512;
fn pick(settings: &Value) -> Value {
    Value::Object(
        ANCHOR_KEYS
            .iter()
            .map(|k| ((*k).to_owned(), settings[*k].clone()))
            .collect(),
    )
}
fn same(a: &Value, b: &Value) -> bool {
    ANCHOR_KEYS
        .iter()
        .all(|k| match (a[*k].as_f64(), b[*k].as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() < 0.011,
            (x, y) => x.is_none() && y.is_none(),
        })
}
/// In memory only, per catalog and photo: the values before the first match
/// and the values the tool last left. A call that finds the photo exactly as
/// the tool left it is a repeat, and its caps count from the first start; any
/// other edit in between starts afresh.
#[derive(Default)]
pub(crate) struct Anchors {
    entries: std::collections::VecDeque<(String, Value, Value)>,
}
impl Anchors {
    /// Values to measure caps from, for a photo currently holding `settings`.
    pub(crate) fn origin(&mut self, key: &str, settings: &Value) -> Value {
        let now = pick(settings);
        if let Some(pos) = self.entries.iter().position(|e| e.0 == key) {
            let (_, start, last) = self.entries.remove(pos).expect("entry");
            if same(&last, &now) {
                self.entries
                    .push_back((key.to_owned(), start.clone(), last));
                return start;
            }
        }
        if self.entries.len() >= ANCHOR_LIMIT {
            self.entries.pop_front();
        }
        self.entries
            .push_back((key.to_owned(), now.clone(), now.clone()));
        now
    }
    /// Record what the photo holds after a match.
    pub(crate) fn wrote(&mut self, key: &str, settings: &Value) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.0 == key) {
            e.2 = pick(settings);
        }
    }
}
fn anchors() -> &'static std::sync::Mutex<Anchors> {
    static A: OnceLock<std::sync::Mutex<Anchors>> = OnceLock::new();
    A.get_or_init(Default::default)
}

async fn target(
    jobs: &Jobs,
    catalog: &Value,
    first: Fetched,
    reference: &Stats,
    o: &Options,
) -> Result<Map<String, Value>> {
    let Fetched {
        photo_ref,
        stats: initial,
        settings: base,
        hash,
    } = first;
    let mut row = Map::new();
    row.insert("photo_ref".into(), json!(photo_ref));
    let key = format!("{catalog}|{photo_ref}");
    let origin = anchors().lock().expect("anchors").origin(&key, &base);
    let mut lp = Loop::new(reference, &initial, &base, o.strength).anchored(&origin);
    let mut detail = Map::new();
    let why = lp.unreliable();
    // A wrong write is worse than none: low coverage only proposes.
    if o.suggest || why == Some("content_differs") {
        let r = lp.residual();
        let proposal = lp
            .plan()
            .map(|u| lp.map.diff(&u, &base))
            .unwrap_or_default();
        row.insert("proposed".into(), Value::Object(proposal));
        row.insert("left".into(), public(&r, lp.coverage));
    } else {
        let (mut settings, mut hash, mut stats) = (base.clone(), hash, initial.clone());
        // Before the first write, one more frame of the unchanged photo sets the
        // noise floor for accepting steps. Identical bytes mean no noise.
        if lp.plan().is_some() {
            if let Some(f) = fetch(jobs, catalog, &photo_ref, Some(&hash)).await?
                && same(&pick(&f.settings), &pick(&base))
            {
                lp = Loop::with_second(reference, &initial, &f.stats, &base, o.strength)
                    .anchored(&origin);
                hash = f.hash;
            }
            lp.pending = None;
            lp.capped = [false; 5];
        }
        let mut stale = false;
        'rounds: while let Some(u) = lp.plan() {
            let values = lp.map.diff(&u, &settings);
            // Every change rounded away: nothing to write.
            if values.is_empty() {
                lp.pending = None;
                break;
            }
            let safety = if lp.writes == 0 {
                o.first.clone()
            } else {
                guard(&settings, &values)
            };
            write(jobs, catalog, &photo_ref, values.clone(), safety).await?;
            for wait in std::iter::once(0).chain(STALE_WAIT_MS) {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                let Some(f) = fetch(jobs, catalog, &photo_ref, Some(&hash)).await? else {
                    continue;
                };
                hash = f.hash.clone();
                // Judge the state Lightroom holds, should it have rounded a value;
                // edits by someone else are caught by expected_settings on the next write.
                if !holds(&f.settings, &values) {
                    lp.pending = Some(lp.map.quantize(&lp.map.read(&f.settings)));
                }
                if lp.responded(&f.stats) {
                    lp.observe(&f.stats);
                    (settings, stats) = (f.settings, f.stats);
                    continue 'rounds;
                }
            }
            // The write happened but no new pixels arrived: count it, return to
            // the last measured state (an unmeasured value would make runs disagree), say so.
            lp.pending = None;
            lp.current = u;
            lp.writes += 1;
            stale = true;
            break;
        }
        let restore = lp.map.diff(&lp.best, &settings);
        let reverted = lp.current != lp.best && !restore.is_empty();
        if reverted {
            let safety = guard(&settings, &restore);
            write(jobs, catalog, &photo_ref, restore.clone(), safety).await?;
            lp.writes += 1;
        }
        let mut now = settings.clone();
        for (k, v) in restore {
            now[k] = v;
        }
        anchors().lock().expect("anchors").wrote(&key, &now);
        let set = lp.map.diff(&lp.best, &base);
        // Tried and measured, but no step beat the noise: not the same as "already matched".
        if set.is_empty() && lp.rejected > 0 {
            row.insert("no_gain".into(), json!(true));
        }
        row.insert("set".into(), Value::Object(set));
        row.insert("left".into(), public(&lp.residual(), lp.coverage));
        row.insert("steps".into(), json!(lp.writes));
        if stale {
            row.insert("preview_not_refreshed".into(), json!(true));
        }
        if o.detail {
            detail.insert("after".into(), stats_json(&stats));
            detail.insert(
                "cost".into(),
                json!(lp.trace.iter().map(|c| r1(*c)).collect::<Vec<_>>()),
            );
            detail.insert("rejected".into(), json!(lp.rejected));
            detail.insert("noise".into(), json!(r1(lp.noise)));
            detail.insert("unmovable".into(), json!(r1(lp.rest)));
            detail.insert("reverted".into(), json!(reverted));
        }
    }
    let capped = lp.capped_keys();
    if !capped.is_empty() {
        row.insert("capped".into(), json!(capped));
    }
    if let Some(why) = why {
        row.insert("unreliable".into(), json!(why));
    }
    if o.detail {
        detail.insert("before".into(), stats_json(&initial));
        detail.insert("reference".into(), stats_json(reference));
        row.insert("m".into(), Value::Object(detail));
    }
    Ok(row)
}

/// Rows with an identical outcome share one entry with a photos list.
fn group(rows: Vec<Map<String, Value>>) -> Vec<Value> {
    let mut out: Vec<Map<String, Value>> = Vec::new();
    for mut row in rows {
        let photo = row.remove("photo_ref").unwrap_or(Value::Null);
        match out.iter_mut().find(|g| {
            g.iter().filter(|(k, _)| *k != "photos").count() == row.len()
                && row.iter().all(|(k, v)| g.get(k) == Some(v))
        }) {
            Some(g) => g["photos"].as_array_mut().expect("photos").push(photo),
            None => {
                row.insert("photos".into(), json!([photo]));
                out.push(row);
            }
        }
    }
    out.into_iter().map(Value::Object).collect()
}

/// Only with detail=true; compact results use self-explanatory names.
const KEY: &str = "left: what is still different from the reference over the colour classes both share, Oklab x100 (about 1 = just noticeable): tone (lightness at L 50), contrast (lightness change at L 0/100), color (cast), sat (chroma change), coverage (0..1 share of the frame compared; below 0.35 nothing is written); m: per class [share %, L, a, b] for dark/mid/light neutrals then red, orange, yellow, green, cyan, blue, purple, and cost per round (the change the sliders are still asked for)";

fn row(photo: &str, status: &str, error: Option<String>) -> Map<String, Value> {
    let mut r = Map::from_iter([
        ("photo_ref".into(), json!(photo)),
        ("status".into(), json!(status)),
    ]);
    if let Some(e) = error {
        r.insert("error".into(), json!(e));
    }
    r
}

pub async fn run(jobs: &Jobs, args: Value) -> Result<Value> {
    let _permit = slots()
        .clone()
        .try_acquire_owned()
        .context("BUSY: a reference match is already running")?;
    let catalog = args["catalog_id"].clone();
    let strings = |k: &str| -> Result<Vec<String>> {
        args[k]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .with_context(|| format!("{k} holds strings"))
            })
            .collect()
    };
    let (targets, ref_ids, files) = (
        strings("photo_ids")?,
        strings("reference_ids")?,
        strings("reference_files")?,
    );
    ensure!(
        (1..=MAX_TARGETS).contains(&targets.len()),
        "photo_ids must hold 1..{MAX_TARGETS} references"
    );
    ensure!(
        (1..=MAX_REFS).contains(&(ref_ids.len() + files.len())),
        "Give 1..{MAX_REFS} references in reference_ids and/or reference_files"
    );
    // Reference files decode on blocking workers while previews are fetched.
    let mut decodes = Vec::new();
    for f in &files {
        let path = config::authorized_path(f, &jobs.config.allowed_roots)?;
        decodes.push(tokio::task::spawn_blocking(move || {
            read_reference(&path).map(|p| measure(&p))
        }));
    }
    let references = fetch_all(jobs, &catalog, &ref_ids).await;
    let firsts = fetch_all(jobs, &catalog, &targets).await;
    let mut measured = Vec::new();
    for d in decodes {
        measured.push(d.await??);
    }
    let mut reference_refs = Vec::new();
    for r in references {
        let f = r?;
        reference_refs.push(f.photo_ref);
        measured.push(f.stats);
    }
    let reference = combine(&measured);
    let mut first = Map::new();
    for k in ["snapshot", "expected_settings"] {
        if let Some(v) = args.get(k) {
            first.insert(k.into(), v.clone());
        }
    }
    let options = Options {
        strength: args["strength"].as_f64().unwrap_or(100.0).clamp(0.0, 100.0) / 100.0,
        suggest: args["suggest_only"] == true,
        detail: args["detail"] == true,
        first,
    };
    let mut rows = Vec::new();
    let mut stopped = false;
    for (photo, fetched) in targets.iter().zip(firsts) {
        if stopped {
            rows.push(row(photo, "unattempted", None));
            continue;
        }
        let result = match fetched {
            Ok(f) if reference_refs.contains(&f.photo_ref) => {
                Err(anyhow::anyhow!("SKIPPED: photo is one of the references"))
            }
            Ok(f) => target(jobs, &catalog, f, &reference, &options).await,
            Err(e) => Err(e),
        };
        match result {
            Ok(r) => rows.push(r),
            Err(e) => {
                let message = e.to_string();
                // Photos are independent; only a lost connection stops the batch.
                stopped = message.contains(crate::bridge::NOT_CONNECTED);
                rows.push(row(photo, "failed", Some(message)));
            }
        }
    }
    let mut out = json!({"results":group(rows)});
    if options.detail {
        out["key"] = json!(KEY);
    }
    if options.suggest {
        out["suggest_only"] = json!(true);
    }
    if stopped {
        out["state"] = json!("partial");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    /// Linear-light patches: dark, mid and light grey, blue (sky), orange (rock,
    /// skin), green (foliage), red.
    const PATCHES: [[f64; 3]; 7] = [
        [0.01, 0.01, 0.01],
        [0.18, 0.18, 0.18],
        [0.6, 0.6, 0.6],
        [0.15, 0.3, 0.65],
        [0.55, 0.25, 0.08],
        [0.08, 0.22, 0.05],
        [0.45, 0.05, 0.06],
    ];
    const EVEN: [f64; 7] = [1.0; 7];
    /// Global change in linear light: gain, white-balance multipliers, contrast
    /// (power around mid grey) and saturation.
    #[derive(Clone, Copy)]
    struct Look {
        gain: f64,
        wb: [f64; 3],
        contrast: f64,
        sat: f64,
    }
    const PLAIN: Look = Look {
        gain: 1.0,
        wb: [1.0; 3],
        contrast: 1.0,
        sat: 1.0,
    };
    fn encode(c: f64) -> u8 {
        let c = c.clamp(0.0, 1.0);
        let v = if c <= 0.003_130_8 {
            12.92 * c
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        (v * 255.0).round() as u8
    }
    /// Vertical bands of the patches, each as wide as its share; a soft ramp
    /// inside each band so classes are not single colours.
    fn scene(shares: [f64; 7], look: Look) -> RgbImage {
        scene_of(&PATCHES, &shares, look)
    }
    fn scene_of(patches: &[[f64; 3]], shares: &[f64], look: Look) -> RgbImage {
        let total = shares.iter().sum::<f64>();
        let mut edges = vec![0.0];
        for s in shares {
            edges.push(edges.last().unwrap() + s / total);
        }
        let last = patches.len() - 1;
        RgbImage::from_fn(280, 120, |x, y| {
            let f = (f64::from(x) + 0.5) / 280.0;
            let i = (0..last).find(|&i| f < edges[i + 1]).unwrap_or(last);
            let ramp = 0.9 + 0.2 * f64::from(y) / 119.0;
            let p = patches[i].map(|c| c * ramp);
            let luma = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            Rgb(std::array::from_fn(|c| {
                let v = ((luma + look.sat * (p[c] - luma)) * look.wb[c] * look.gain).max(1e-6);
                encode(0.18 * (v / 0.18).powf(look.contrast))
            }))
        })
    }
    fn assess(target: &RgbImage, reference: &RgbImage) -> (Loop, [f64; 5]) {
        let mut lp = Loop::new(
            &measure(reference),
            &measure(target),
            &json!({"Temperature":5500}),
            1.0,
        );
        let start = lp.origin;
        let moved = lp
            .plan()
            .map_or([0.0; 5], |u| std::array::from_fn(|i| u.s[i] - start.s[i]));
        (lp, moved)
    }

    #[test]
    fn oklab_and_classes() {
        assert!(oklab(1.0, 1.0, 1.0)[1].abs() < 1e-4);
        let class = |rgb: [f64; 3]| {
            let lab = oklab(rgb[0], rgb[1], rgb[2]);
            class_of(
                (lab[0] * 100.0) as f32,
                (lab[1] * 100.0) as f32,
                (lab[2] * 100.0) as f32,
            )
        };
        let got = PATCHES.map(class);
        assert_eq!(got, [0, 1, 2, 8, 4, 6, 3]);
    }

    #[test]
    fn same_regions_in_other_shares_propose_nothing() {
        let a = scene([0.5, 1.0, 3.0, 4.0, 0.6, 0.5, 0.4], PLAIN);
        let b = scene([3.0, 1.0, 0.4, 0.5, 2.5, 3.0, 0.6], PLAIN);
        let (lp, moved) = assess(&a, &b);
        println!(
            "coverage {} cost {} moved {moved:?} left {:?}",
            lp.coverage,
            lp.best_cost,
            lp.residual()
        );
        assert!(lp.coverage > MIN_COVERAGE, "{}", lp.coverage);
        assert!(lp.best_cost < 1.0, "{}", lp.best_cost);
        assert!(moved[0].abs() <= 0.1 && moved[1].abs() <= 3.0, "{moved:?}");
        assert!(
            moved[2].abs() <= 3.0 && moved[3].abs() <= 3.0 && moved[4].abs() <= 3.0,
            "{moved:?}"
        );
    }

    #[test]
    fn a_known_global_change_is_recovered_alone() {
        let reference = scene(EVEN, PLAIN);
        let at = |look: Look| assess(&scene(EVEN, look), &reference).0.residual();
        let [tone, contrast, b, a, sat] = at(Look { gain: 0.6, ..PLAIN });
        assert!(tone < -4.0, "darker: {tone}");
        assert!(contrast.abs() < 3.0 && len([a, b]) < 1.0 && sat.abs() < 1.5);
        let [tone, contrast, b, _, sat] = at(Look {
            wb: [1.1, 1.0, 0.85],
            ..PLAIN
        });
        assert!(b > 0.8, "warm: {b}");
        assert!(tone.abs() < 1.5 && contrast.abs() < 3.0 && sat.abs() < 1.5);
        let [tone, contrast, b, a, sat] = at(Look { sat: 0.6, ..PLAIN });
        assert!(sat < -2.0, "flat colour: {sat}");
        assert!(tone.abs() < 1.5 && contrast.abs() < 3.0 && len([a, b]) < 1.0);
        let [tone, contrast, b, a, sat] = at(Look {
            contrast: 0.8,
            ..PLAIN
        });
        assert!(contrast < -3.0, "low contrast: {tone} {contrast} {sat}");
        assert!(len([a, b]) < 1.0 && sat.abs() < 2.0, "{tone} {sat}");
    }

    #[test]
    fn different_content_is_flagged_and_only_proposed() {
        let reference = scene([0.0, 0.0, 0.0, 5.0, 0.0, 0.0, 0.0], PLAIN);
        let target = scene([0.0, 0.0, 0.0, 0.0, 3.0, 0.0, 2.0], PLAIN);
        let (lp, _) = assess(&target, &reference);
        assert!(lp.coverage < MIN_COVERAGE);
        assert_eq!(lp.unreliable(), Some("content_differs"));
        let (lp, _) = assess(&reference, &reference);
        assert_eq!(lp.unreliable(), Some("no_neutrals"));
    }

    /// A fake Lightroom: sliders act non-linearly, with a per-photo response.
    struct Fake {
        k: f64,
        cast: [f64; 3],
        dark: f64,
        patches: Vec<[f64; 3]>,
        shares: Vec<f64>,
        map: Mapping,
        /// Preview noise: 0 for none, else the seed of small per-render jitter.
        noise: u64,
        renders: std::cell::Cell<u64>,
    }
    impl Fake {
        fn new(k: f64, cast: [f64; 3], dark: f64, kelvin: bool) -> Self {
            Fake {
                k,
                cast,
                dark,
                patches: PATCHES.to_vec(),
                shares: vec![2.0, 1.0, 0.5, 3.0, 1.0, 2.0, 0.5],
                map: Mapping::new(kelvin, false),
                noise: 0,
                renders: std::cell::Cell::new(0),
            }
        }
        fn render(&self, u: &Controls) -> Stats {
            let [exp, con, temp, tint, sat] = u.s;
            let stops = (exp * self.k * 0.9).tanh() * 1.6 / self.k;
            // Kelvin: minus mired, neutral at 5500 K; relative: neutral at 0.
            let shift = if self.map.kelvin { temp + 182.0 } else { temp };
            let warm = (shift / 60.0).tanh() * 0.35 * self.k;
            let look = Look {
                gain: self.dark * 2f64.powf(stops),
                wb: [
                    self.cast[0] * (1.0 + warm) * (1.0 + tint / 400.0),
                    self.cast[1] * (1.0 - tint / 300.0),
                    self.cast[2] * (1.0 - warm),
                ],
                contrast: 1.0 + (con / 100.0 * self.k).tanh() * 0.5,
                sat: (1.0 + (sat / 100.0).tanh() * if self.map.vibrance { 0.7 } else { 1.0 })
                    .max(0.0),
            };
            let mut m = measure(&scene_of(&self.patches, &self.shares, look));
            if self.noise > 0 {
                // Another JPEG of the same state (cache level or thumbnail) measures slightly differently.
                let n = self.renders.get() + 1;
                self.renders.set(n);
                let mut x = self.noise.wrapping_mul(6_364_136_223_846_793_005) ^ n;
                let mut jitter = |size: f64| {
                    x = x
                        .wrapping_mul(6_364_136_223_846_793_005)
                        .wrapping_add(1_442_695_040_888_963_407);
                    ((x >> 33) as f64 / f64::from(1u32 << 31) - 0.5) * 2.0 * size
                };
                // Per colour class, as another JPEG of the same state differs:
                // lightness +-0.4, a and b +-0.3, chroma +-3%.
                let mut bins = vec![[0.0; 5]; GROUPS * BINS];
                for class in 0..CLASSES {
                    let (dl, da, db) = (jitter(0.4), jitter(0.3), jitter(0.3));
                    m.hc[class] *= 1.0 + jitter(0.03);
                    let (group, zone) = if class < NEUTRAL {
                        let edge = |z: usize| ZONES.get(z).map_or(BINS, |&e| e as usize);
                        (0, class.checked_sub(1).map_or(0, edge)..edge(class))
                    } else {
                        (class - NEUTRAL + 1, 0..BINS)
                    };
                    for i in zone {
                        let b = m.bins[group * BINS + i];
                        if b[0] <= 0.0 {
                            continue;
                        }
                        let moved = [
                            b[0],
                            b[1] + dl * b[0],
                            b[2] + da * b[0],
                            b[3] + db * b[0],
                            b[4],
                        ];
                        let at = (moved[1] / b[0]).clamp(0.0, BINS as f64 - 0.001) as usize;
                        for (s, v) in bins[group * BINS + at].iter_mut().zip(moved) {
                            *s += v;
                        }
                    }
                }
                m.bins = bins;
            }
            m
        }
    }

    fn run_loop(fake: &mut Fake, reference: &Stats, settings: &Value) -> Loop {
        let start = fake.map.read(settings);
        let m0 = fake.render(&start);
        let mut lp = if fake.noise > 0 {
            Loop::with_second(reference, &m0, &fake.render(&start), settings, 1.0)
        } else {
            Loop::new(reference, &m0, settings, 1.0)
        };
        fake.map = lp.map;
        while let Some(u) = lp.plan() {
            let before = lp.best_cost;
            let m = fake.render(&u);
            assert!(lp.responded(&m));
            lp.observe(&m);
            // The best never gets worse.
            assert!(lp.best_cost <= before);
        }
        assert!(lp.writes <= ROUNDS);
        lp
    }

    #[test]
    fn closed_loop_converges_on_different_photos() {
        let reference = measure(&scene(
            EVEN,
            Look {
                wb: [1.04, 1.0, 0.95],
                contrast: 1.1,
                sat: 1.15,
                ..PLAIN
            },
        ));
        let mut early = false;
        for (k, cast, dark) in [
            (1.0, [0.97, 1.0, 1.05], 0.7),
            (0.6, [1.0, 1.02, 1.0], 1.3),
            (1.5, [0.98, 1.0, 1.03], 0.85),
        ] {
            let settings = json!({"Temperature":5500,"Tint":0,"Exposure2012":0});
            let mut fake = Fake::new(k, cast, dark, true);
            let lp = run_loop(&mut fake, &reference, &settings);
            println!(
                "k={k}: cost {:?} writes {} rejected {}",
                lp.trace, lp.writes, lp.rejected
            );
            early |= lp.writes < ROUNDS;
            if lp.trace.last() > Some(&lp.best_cost) {
                assert!(lp.rejected > 0 && lp.current != lp.best);
            }
            assert!(lp.best_cost < lp.trace[0] * 0.6, "k={k}: {:?}", lp.trace);
            let set = lp.map.diff(&lp.best, &settings);
            assert!(set.contains_key("Exposure2012"), "{set:?}");
            let own = lp.map.values(&lp.origin);
            assert!(set.keys().all(|k| own.contains_key(k)) && own.len() == 5);
            let t = set
                .get("Temperature")
                .and_then(Value::as_f64)
                .unwrap_or(5500.0);
            assert!((2000.0..=50000.0).contains(&t) && t.fract() == 0.0);
        }
        assert!(early, "one photo should stop before the round limit");
    }

    #[test]
    fn loop_stops_early_and_restores_after_a_worse_first_write() {
        let reference = measure(&scene(EVEN, PLAIN));
        let settings = json!({"Temperature":0,"Tint":0});
        let mut same = Fake::new(1.0, [1.0; 3], 1.0, false);
        assert_eq!(run_loop(&mut same, &reference, &settings).writes, 0);
        // A first write that measures worse: one restore, then stop (two History steps).
        let dark = measure(&scene(EVEN, Look { gain: 0.6, ..PLAIN }));
        let mut lp = Loop::new(&reference, &dark, &settings, 1.0);
        let start = lp.best;
        assert!(lp.plan().is_some());
        lp.observe(&measure(&scene(EVEN, Look { gain: 0.4, ..PLAIN })));
        assert!(lp.plan().is_none());
        assert_eq!((lp.best, lp.writes, lp.rejected), (start, 1, 1));
        assert!(lp.current != lp.best);
        // Strength 0 asks for nothing.
        let mut none = Loop::new(&reference, &dark, &settings, 0.0);
        assert!(none.plan().is_none());
    }

    #[test]
    fn stale_frames_are_retried_not_rejected() {
        let reference = measure(&scene(EVEN, PLAIN));
        let dark = measure(&scene(EVEN, Look { gain: 0.6, ..PLAIN }));
        let mut lp = Loop::new(&reference, &dark, &json!({}), 1.0);
        assert!(lp.plan().is_some());
        // The old pixels again (another JPEG of the same state): no response.
        assert!(!lp.responded(&dark));
        assert!(lp.responded(&measure(&scene(EVEN, Look { gain: 0.8, ..PLAIN }))));
        assert_eq!(lp.rejected, 0);
    }

    #[test]
    fn caps_hold_and_are_reported() {
        let reference = measure(&scene(EVEN, PLAIN));
        let dark = measure(&scene(
            EVEN,
            Look {
                gain: 0.3,
                wb: [0.8, 1.0, 1.3],
                ..PLAIN
            },
        ));
        let settings = json!({"Temperature":5000,"Exposure2012":0.5});
        let mut lp = Loop::new(&reference, &dark, &settings, 1.0);
        let start = lp.origin;
        let mut total = [0.0; 5];
        while let Some(u) = lp.plan() {
            total = std::array::from_fn(|i| u.s[i] - start.s[i]);
            // Every response is weak: the loop keeps pushing into the caps.
            lp.observe(&measure(&scene(
                EVEN,
                Look {
                    gain: 0.3 * 2f64.powf(total[0]),
                    wb: [0.8, 1.0, 1.3],
                    ..PLAIN
                },
            )));
        }
        assert!(total[0] <= 1.0 + 1e-9, "{total:?}");
        assert!(total[TEMP].abs() <= KELVIN_CAP * 200.0 + 1.0);
        let values = lp.map.values(&lp.best);
        assert!(values["Exposure2012"].as_f64().unwrap() <= 1.5 + 1e-9);
        assert!(
            lp.capped_keys().contains(&"Exposure2012"),
            "{:?}",
            lp.capped_keys()
        );
    }

    #[test]
    fn relative_white_balance_keys() {
        let map = Mapping::new(false, false);
        let settings = json!({"Temperature":10});
        let mut next = map.read(&settings);
        assert!((next.s[TEMP] - 10.0).abs() < 1e-9);
        next.s[TEMP] = 400.0;
        let d = map.diff(&next, &settings);
        assert_eq!(d["Temperature"], json!(100.0));
        assert!(!d.contains_key("Tint") && !d.contains_key("Exposure2012"));
        let kelvin = Mapping::new(true, true);
        let k = kelvin.read(&json!({"Temperature":5000}));
        assert_eq!(kelvin.values(&k)["Temperature"], json!(5000.0));
        assert!(kelvin.values(&k).contains_key("Vibrance"));
        // The validator's cutoff decides the representation.
        let at = |t: f64| {
            Loop::new(
                &Stats::default(),
                &Stats::default(),
                &json!({"Temperature":t}),
                1.0,
            )
            .map
            .kelvin
        };
        assert!(!at(999.0) && at(1000.0));
    }

    #[test]
    fn reference_files_are_checked() {
        let dir = std::env::temp_dir().join(format!("lrmcp-match-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("ref.jpg");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n0000").unwrap();
        assert!(
            read_reference(&png)
                .unwrap_err()
                .to_string()
                .starts_with("REFERENCE_NOT_JPEG")
        );
        let broken = dir.join("broken.jpg");
        std::fs::write(&broken, [0xFF, 0xD8, 0xFF, 0xE0, 0, 1, 2]).unwrap();
        assert!(
            read_reference(&broken)
                .unwrap_err()
                .to_string()
                .starts_with("REFERENCE_UNREADABLE")
        );
        let good = dir.join("good.jpg");
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(&scene(EVEN, PLAIN))
            .unwrap();
        std::fs::write(&good, jpeg).unwrap();
        assert!(read_reference(&good).is_ok());
        // Outside allowed roots: refused before anything is read.
        let elsewhere = dir.join("inside");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let err = config::authorized_path(good.to_str().unwrap(), &[elsewhere]).unwrap_err();
        assert!(err.to_string().contains("outside allowed_roots"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn identical_outcomes_share_one_entry() {
        let row = |p: &str, n: u64| {
            Map::from_iter([("photo_ref".into(), json!(p)), ("steps".into(), json!(n))])
        };
        let out = group(vec![row("1", 0), row("2", 0), row("3", 1)]);
        assert_eq!(
            out,
            vec![
                json!({"steps":0,"photos":["1","2"]}),
                json!({"steps":1,"photos":["3"]})
            ]
        );
    }

    #[test]
    fn a_matched_photo_writes_nothing() {
        let reference = measure(&scene(EVEN, PLAIN));
        // Values that do not sit on the written grid stay untouched.
        let settings = json!({"Temperature":5512,"Exposure2012":0.33,"Contrast2012":7});
        let mut lp = Loop::new(&reference, &reference, &settings, 1.0);
        assert!(lp.plan().is_none());
        assert!(lp.map.diff(&lp.best, &settings).is_empty());
        let mut moved = lp.best;
        moved.s[1] += 10.0;
        assert_eq!(
            lp.map.diff(&moved, &settings).keys().collect::<Vec<_>>(),
            vec!["Contrast2012"]
        );
    }

    #[test]
    fn repeats_keep_caps_from_the_first_start() {
        let mut anchors = Anchors::default();
        let before = json!({"Contrast2012":0,"Temperature":5500});
        assert_eq!(anchors.origin("c|1", &before)["Contrast2012"], json!(0));
        let after = json!({"Contrast2012":-30,"Temperature":5500});
        anchors.wrote("c|1", &after);
        // The photo as the tool left it: a repeat, caps count from the first start.
        assert_eq!(anchors.origin("c|1", &after)["Contrast2012"], json!(0));
        // Changed by hand in between: a fresh start.
        let edited = json!({"Contrast2012":-10,"Temperature":5500});
        assert_eq!(anchors.origin("c|1", &edited)["Contrast2012"], json!(-10));
        for i in 0..ANCHOR_LIMIT + 5 {
            anchors.origin(&format!("c|{}", i + 10), &before);
        }
        assert!(anchors.entries.len() <= ANCHOR_LIMIT);
        // A loop anchored at the first start cannot pass the cap again.
        let flat = measure(&scene(
            EVEN,
            Look {
                contrast: 0.6,
                ..PLAIN
            },
        ));
        let settings = json!({"Contrast2012":-30,"Temperature":5500});
        let mut lp = Loop::new(&flat, &measure(&scene(EVEN, PLAIN)), &settings, 1.0)
            .anchored(&json!({"Contrast2012":0,"Temperature":5500}));
        if let Some(u) = lp.plan() {
            assert!(u.s[1] >= -30.0, "{:?}", u.s);
        }
    }

    #[test]
    fn noisy_previews_give_the_same_result() {
        let reference = measure(&scene(
            EVEN,
            Look {
                wb: [1.04, 1.0, 0.95],
                contrast: 1.1,
                sat: 0.9,
                ..PLAIN
            },
        ));
        let settings = json!({"Temperature":5500,"Tint":0,"Exposure2012":0});
        let finals = (1..=6)
            .map(|seed| {
                let mut fake = Fake::new(1.0, [0.97, 1.0, 1.05], 0.75, true);
                fake.noise = seed;
                let lp = run_loop(&mut fake, &reference, &settings);
                lp.map.values(&lp.best)
            })
            .collect::<Vec<_>>();
        for f in &finals {
            for (k, v) in f {
                let first = finals[0][k].as_f64().unwrap();
                let tol = match k.as_str() {
                    "Temperature" => 50.0,
                    "Exposure2012" => 0.1,
                    // The contrast slope comes from class lightness, ±0.4 here per
                    // frame; one residual unit is about 3 Contrast points.
                    "Contrast2012" => 5.0,
                    _ => 3.0,
                };
                assert!(
                    (v.as_f64().unwrap() - first).abs() <= tol + 1e-9,
                    "{k}: {finals:?}"
                );
            }
        }
    }

    fn noisy_start(seed: u64) -> (Fake, Loop, Value) {
        let reference = measure(&scene(
            EVEN,
            Look {
                contrast: 0.9,
                ..PLAIN
            },
        ));
        let settings = json!({"Temperature":5500,"Tint":0,"Exposure2012":0});
        let mut fake = Fake::new(1.0, [1.0; 3], 0.85, true);
        fake.noise = seed;
        let start = fake.map.read(&settings);
        let (m0, m1) = (fake.render(&start), fake.render(&start));
        let lp = Loop::with_second(&reference, &m0, &m1, &settings, 1.0);
        fake.map = lp.map;
        (fake, lp, settings)
    }

    #[test]
    fn a_real_nine_percent_gain_is_kept() {
        for seed in 1..=12 {
            let (_, mut lp, _) = noisy_start(seed);
            // The live case: 6.6 measured 6.0 after the step.
            lp.best_cost = 6.6;
            assert!(lp.gains_enough(6.0), "seed {seed}: noise {}", lp.noise);
            assert!(!lp.gains_enough(6.55));
        }
    }

    #[test]
    fn a_step_that_only_meets_noise_is_rejected_and_flagged() {
        for seed in 1..=12 {
            let (fake, mut lp, settings) = noisy_start(seed);
            let start = lp.best;
            assert!(lp.plan().is_some());
            // The preview shows the photo unchanged: only noise differs.
            lp.observe(&fake.render(&start));
            assert_eq!(
                (lp.rejected, lp.best),
                (1, start),
                "seed {seed}: {:?}",
                lp.trace
            );
            assert!(lp.plan().is_none());
            // What target() reports as no_gain: tried, nothing kept.
            assert!(lp.map.diff(&lp.best, &settings).is_empty());
        }
    }

    #[test]
    fn a_muted_reference_lowers_saturation() {
        let reference = measure(&scene(EVEN, Look { sat: 0.45, ..PLAIN }));
        let settings = json!({"Temperature":5500});
        let mut fake = Fake::new(1.0, [1.0; 3], 1.0, true);
        let lp = run_loop(&mut fake, &reference, &settings);
        let set = lp.map.diff(&lp.best, &settings);
        assert!(!lp.map.vibrance && !set.contains_key("Vibrance"), "{set:?}");
        assert!(set["Saturation"].as_f64().unwrap() < -10.0, "{set:?}");
        // And a vivid one raises it, with Vibrance.
        let vivid = measure(&scene(EVEN, Look { sat: 1.5, ..PLAIN }));
        let lp = run_loop(&mut Fake::new(1.0, [1.0; 3], 1.0, true), &vivid, &settings);
        assert!(lp.map.vibrance);
        assert!(
            lp.map.diff(&lp.best, &settings)["Vibrance"]
                .as_f64()
                .unwrap()
                > 10.0
        );
    }

    /// A coast in haze, linear light: sky, sea, shadow, lit rock, trees. The
    /// sky (L 68 to 72) lies across the edge between the mid and light zones.
    const COAST: [[f64; 3]; 5] = [
        [0.343, 0.343, 0.343],
        [0.075, 0.075, 0.075],
        [0.02, 0.02, 0.02],
        [0.55, 0.3, 0.12],
        [0.05, 0.12, 0.03],
    ];
    const COAST_WIDE: [f64; 5] = [5.0, 2.5, 1.0, 1.0, 0.5];
    const COAST_NEAR: [f64; 5] = [3.0, 2.0, 2.0, 1.5, 1.5];
    fn coast(shares: [f64; 5], look: Look) -> Stats {
        measure(&scene_of(&COAST, &shares, look))
    }
    fn first_plan(target: &Stats, reference: &Stats) -> (Loop, [f64; 5]) {
        let settings = json!({"Temperature":5500});
        let mut lp = Loop::new(reference, target, &settings, 1.0);
        let start = lp.origin;
        let moved = lp
            .plan()
            .map_or([0.0; 5], |u| std::array::from_fn(|i| u.s[i] - start.s[i]));
        (lp, moved)
    }

    #[test]
    fn a_brighter_target_is_darkened_across_a_zone_edge() {
        // The target is the same coast framed closer and 0.58 stops brighter:
        // its sky sits wholly in the light zone, the reference's across the
        // edge. Fixed zones compared the reference sky with the target's sea
        // and asked for a brighter, flatter picture.
        let reference = coast(COAST_WIDE, PLAIN);
        let target = coast(COAST_NEAR, Look { gain: 1.5, ..PLAIN });
        let (lp, moved) = first_plan(&target, &reference);
        assert!(lp.residual()[0] > 4.0, "{:?}", lp.residual());
        assert!((-0.75..=-0.45).contains(&moved[0]), "exposure {moved:?}");
        assert!(moved[1].abs() <= 3.0, "contrast {moved:?}");
        assert!(lp.coverage > MIN_COVERAGE && lp.unreliable().is_none());
        // And the other way round.
        let (_, moved) = first_plan(&reference, &target);
        assert!((0.45..=0.75).contains(&moved[0]), "exposure {moved:?}");
        // Closed loop on noisy previews: ends near the true change, never brighter.
        let settings = json!({"Temperature":5500,"Tint":0,"Exposure2012":0});
        for seed in 1..=6 {
            let mut fake = Fake::new(1.0, [1.0; 3], 1.5, true);
            (fake.patches, fake.shares) = (COAST.to_vec(), COAST_NEAR.to_vec());
            fake.noise = seed;
            let lp = run_loop(&mut fake, &reference, &settings);
            let set = lp.map.diff(&lp.best, &settings);
            let exposure = set["Exposure2012"].as_f64().unwrap();
            assert!((-0.7..=-0.3).contains(&exposure), "seed {seed}: {set:?}");
            let contrast = set.get("Contrast2012").and_then(Value::as_f64);
            assert!(contrast.unwrap_or(0.0).abs() <= 5.0, "seed {seed}: {set:?}");
            assert!(
                lp.best_cost < lp.trace[0] * 0.3,
                "seed {seed}: {:?}",
                lp.trace
            );
        }
    }

    #[test]
    fn framing_alone_proposes_no_tone_change() {
        let reference = coast(COAST_WIDE, PLAIN);
        // The same coast and light: closer, nearly all sky, and no sky at all.
        for shares in [
            COAST_NEAR,
            [8.0, 0.5, 0.3, 0.8, 0.4],
            [0.0, 4.0, 3.0, 2.0, 1.0],
            [1.0, 1.0, 5.0, 0.5, 2.5],
        ] {
            let (lp, moved) = first_plan(&coast(shares, PLAIN), &reference);
            assert_eq!(moved, [0.0; 5], "{shares:?}: {:?}", lp.residual());
        }
        // A real change is still read under another framing: mostly sky, darker.
        let dark = coast([8.0, 0.5, 0.3, 0.8, 0.4], Look { gain: 0.7, ..PLAIN });
        let (_, moved) = first_plan(&dark, &reference);
        assert!((0.35..=0.65).contains(&moved[0]), "exposure {moved:?}");
        assert!(moved[1].abs() <= 3.0, "contrast {moved:?}");
        // Lower contrast on top of another framing is read as contrast.
        let flat = coast(
            COAST_NEAR,
            Look {
                contrast: 0.8,
                ..PLAIN
            },
        );
        let (lp, moved) = first_plan(&flat, &reference);
        assert!(moved[1] > 10.0, "{moved:?} {:?}", lp.residual());
    }
}
