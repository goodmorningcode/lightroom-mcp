//! Reference colour matching. Previews of the references and targets are
//! measured locally in Oklab (from sRGB); targets are moved toward the
//! reference with global Develop controls only, in a short closed loop that
//! re-measures after every write and never keeps a step that measured worse.
//! No image leaves the companion.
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
/// Back-off between re-fetches when a preview's bytes did not change after a write:
/// at most 2.25 s of waiting per write.
const STALE_WAIT_MS: [u64; 4] = [150, 300, 600, 1200];
/// Mean-shift bandwidth for colour balance, Oklab x100 units.
const SIGMA: f64 = 4.0;
/// Temperature below this is the relative scale of rendered files, at or above it
/// Kelvin (raw). Same cutoff as the plugin's validator (Validate.lua, INVALID_WHITE_BALANCE).
const KELVIN_MIN: f64 = 1000.0;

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
fn add(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

/// Robust picture statistics; every value in Oklab x100 (L 0..100).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Stats {
    /// Lightness percentiles 5, 25, 50, 75, 95.
    l: [f64; 5],
    /// Mean chroma with the most saturated 2% trimmed.
    c: f64,
    /// Colour balance: mean-shift mode of (a, b) started at neutral.
    wb: [f64; 2],
    /// Balance of the darkest and brightest quarters, relative to `wb`.
    tint: [[f64; 2]; 2],
    /// Percent of colour-valid pixels within 5 units of `wb`.
    neutral: f64,
    /// Chroma-weighted hue histogram (6 bins, sums to 1): the content signature.
    hue: [f64; 6],
}

impl Stats {
    /// What each plain slider drives, in slider order: median lightness,
    /// p95-p5 spread, b (blue-yellow), a (green-magenta), chroma.
    fn metrics(&self) -> [f64; 5] {
        [
            self.l[2],
            self.l[4] - self.l[0],
            self.wb[1],
            self.wb[0],
            self.c,
        ]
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

/// Oklab to linear sRGB.
pub(crate) fn linear(lab: [f64; 3]) -> [f64; 3] {
    let [l, a, b] = lab;
    let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_,
        -1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701 * s_,
    ]
}

/// Lightroom Color Grading hue (HSV hue of the sRGB colour, degrees) of an Oklab direction.
pub(crate) fn grading_hue(d: [f64; 2]) -> f64 {
    let n = len(d).max(1e-9);
    let rgb = linear([0.65, d[0] / n * 0.08, d[1] / n * 0.08]).map(|c| c.clamp(0.0, 1.0));
    let max = rgb.iter().cloned().fold(0.0, f64::max);
    let min = rgb.iter().cloned().fold(1.0, f64::min);
    let delta = (max - min).max(1e-9);
    let h = if max == rgb[0] {
        60.0 * ((rgb[1] - rgb[2]) / delta)
    } else if max == rgb[1] {
        60.0 * ((rgb[2] - rgb[0]) / delta + 2.0)
    } else {
        60.0 * ((rgb[0] - rgb[1]) / delta + 4.0)
    };
    h.rem_euclid(360.0)
}

/// Mean shift in the (a, b) plane from `start` with a Gaussian kernel: finds the
/// nearest dense colour cluster, which for a near-neutral start is the grey
/// world of the scene, not the average of its saturated subjects.
fn mean_shift(points: &[[f32; 2]], start: [f64; 2]) -> [f64; 2] {
    let mut c = start;
    for _ in 0..6 {
        let (mut sa, mut sb, mut sw) = (0.0, 0.0, 0.0);
        for p in points {
            let p = [f64::from(p[0]), f64::from(p[1])];
            let d = sub(p, c);
            let w = (-(d[0] * d[0] + d[1] * d[1]) / (2.0 * SIGMA * SIGMA)).exp();
            sa += w * p[0];
            sb += w * p[1];
            sw += w;
        }
        if sw < 1e-6 * points.len().max(1) as f64 {
            break;
        }
        c = [sa / sw, sb / sw];
    }
    c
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
    let mut lights = Vec::with_capacity(img.len() / 3);
    let mut colour = Vec::with_capacity(img.len() / 3);
    for p in img.pixels() {
        let lab = oklab(lut[p[0] as usize], lut[p[1] as usize], lut[p[2] as usize]);
        let l = (lab[0] * 100.0) as f32;
        lights.push(l);
        // Clipped pixels carry no colour information.
        if p.0.iter().all(|&c| c < 250) && p.0.iter().any(|&c| c > 4) {
            colour.push([l, (lab[1] * 100.0) as f32, (lab[2] * 100.0) as f32]);
        }
    }
    lights.sort_unstable_by(f32::total_cmp);
    let l = [0.05, 0.25, 0.5, 0.75, 0.95].map(|q| {
        lights
            .get(((lights.len().max(1) - 1) as f64 * q).round() as usize)
            .map_or(0.0, |x| f64::from(*x))
    });
    let mut chroma = colour.iter().map(|p| p[1].hypot(p[2])).collect::<Vec<_>>();
    let keep = ((chroma.len() as f64 * 0.98).ceil() as usize).min(chroma.len());
    if keep > 0 && keep < chroma.len() {
        chroma.select_nth_unstable_by(keep, f32::total_cmp);
    }
    let c = chroma[..keep].iter().map(|&x| f64::from(x)).sum::<f64>() / keep.max(1) as f64;
    // Mid tones for the balance, darkest and brightest quarters for the tonal tint.
    let (q1, q3) = (l[1] as f32, l[3] as f32);
    let (mut mids, mut shadows, mut highs) = (Vec::new(), Vec::new(), Vec::new());
    for p in &colour {
        let ab = [p[1], p[2]];
        if (15.0..=95.0).contains(&p[0]) {
            mids.push(ab);
        }
        if p[0] <= q1 {
            shadows.push(ab);
        }
        if p[0] >= q3 {
            highs.push(ab);
        }
    }
    let wb = mean_shift(&mids, [0.0, 0.0]);
    let near = mids
        .iter()
        .filter(|p| len(sub([f64::from(p[0]), f64::from(p[1])], wb)) < 5.0)
        .count();
    let mut hue = [0.0; 6];
    for p in &colour {
        let ch = f64::from(p[1].hypot(p[2]));
        if ch > 3.0 {
            let angle = f64::from(p[2]).atan2(f64::from(p[1])) + std::f64::consts::PI;
            hue[((angle / std::f64::consts::TAU * 6.0) as usize).min(5)] += ch;
        }
    }
    let total = hue.iter().sum::<f64>();
    if total > 0.0 {
        hue = hue.map(|h| h / total);
    }
    Stats {
        l,
        c,
        wb,
        tint: [
            sub(mean_shift(&shadows, wb), wb),
            sub(mean_shift(&highs, wb), wb),
        ],
        neutral: near as f64 * 100.0 / mids.len().max(1) as f64,
        hue,
    }
}

/// Several references: every statistic averaged.
pub(crate) fn combine(all: &[Stats]) -> Stats {
    let n = all.len().max(1) as f64;
    let avg = |f: &dyn Fn(&Stats) -> f64| all.iter().map(f).sum::<f64>() / n;
    Stats {
        l: std::array::from_fn(|i| avg(&|s| s.l[i])),
        c: avg(&|s| s.c),
        wb: std::array::from_fn(|i| avg(&|s| s.wb[i])),
        tint: std::array::from_fn(|t| std::array::from_fn(|i| avg(&|s| s.tint[t][i]))),
        neutral: avg(&|s| s.neutral),
        hue: std::array::from_fn(|i| avg(&|s| s.hue[i])),
    }
}

/// The goal for a target: its own statistics moved `strength` (0..1) toward the reference.
fn goal(target: &Stats, reference: &Stats, strength: f64) -> Stats {
    let mix = |t: f64, r: f64| t + strength * (r - t);
    Stats {
        l: std::array::from_fn(|i| mix(target.l[i], reference.l[i])),
        c: mix(target.c, reference.c),
        wb: std::array::from_fn(|i| mix(target.wb[i], reference.wb[i])),
        tint: std::array::from_fn(|t| {
            std::array::from_fn(|i| mix(target.tint[t][i], reference.tint[t][i]))
        }),
        ..reference.clone()
    }
}

/// Measured minus goal: per plain slider metric, then shadow and highlight tint.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Residual {
    s: [f64; 5],
    tint: [[f64; 2]; 2],
}
fn residual(m: &Stats, g: &Stats) -> Residual {
    let (a, b) = (m.metrics(), g.metrics());
    Residual {
        s: std::array::from_fn(|i| a[i] - b[i]),
        tint: [sub(m.tint[0], g.tint[0]), sub(m.tint[1], g.tint[1])],
    }
}
impl Residual {
    fn balance(&self) -> f64 {
        len([self.s[3], self.s[2]])
    }
    fn tints(&self) -> f64 {
        0.5 * (len(self.tint[0]).powi(2) + len(self.tint[1]).powi(2))
    }
    /// One number to minimise: roughly "just noticeable differences".
    pub(crate) fn cost(&self) -> f64 {
        let [tone, spread, _, _, c] = self.s;
        (tone.powi(2) + (spread / 2.0).powi(2) + self.balance().powi(2) + c.powi(2) + self.tints())
            .sqrt()
    }
    fn close(&self) -> bool {
        let [tone, spread, _, _, c] = self.s;
        tone.abs() < 1.5
            && spread.abs() < 3.0
            && self.balance() < 1.0
            && c.abs() < 1.0
            && self.tint.iter().all(|t| len(*t) < 1.5)
    }
    /// Public form: what is left, colour balance including tonal tint.
    fn public(&self) -> Value {
        let colour = (self.balance().powi(2) + self.tints()).sqrt();
        json!({"tone":r1(self.s[0]),"contrast":r1(self.s[1]),"color":r1(colour),"sat":r1(self.s[4])})
    }
}

/// A plain slider: Develop key (Vibrance/Saturation chosen per photo), dead band
/// on its residual, largest step per round, smallest change to learn from,
/// symmetric range and stored precision.
struct Slider {
    key: &'static str,
    band: f64,
    step: f64,
    learn: f64,
    range: f64,
    unit: f64,
}
#[rustfmt::skip]
const SLIDERS: [Slider; 5] = [
    Slider { key: "Exposure2012", band: 0.8, step: 1.5, learn: 0.05, range: 5.0, unit: 0.01 },
    Slider { key: "Contrast2012", band: 2.0, step: 40.0, learn: 3.0, range: 100.0, unit: 1.0 },
    // Relative scale; Kelvin is converted to minus mired (see `Mapping`).
    Slider { key: "Temperature", band: 0.6, step: 40.0, learn: 3.0, range: 100.0, unit: 1.0 },
    Slider { key: "Tint", band: 0.6, step: 40.0, learn: 3.0, range: 150.0, unit: 1.0 },
    Slider { key: "Saturation", band: 0.6, step: 40.0, learn: 3.0, range: 100.0, unit: 1.0 },
];
const TEMP: usize = 2;
const SAT: usize = 4;
/// Color Grading shadow and highlight wheels (legacy SplitToning names).
const WHEELS: [(&str, &str); 2] = [
    ("SplitToningShadowHue", "SplitToningShadowSaturation"),
    ("SplitToningHighlightHue", "SplitToningHighlightSaturation"),
];
/// Largest wheel change per round, smallest to learn from, and the highest
/// saturation written (beyond it the tint becomes a look).
const WHEEL_STEP: f64 = 30.0;
const WHEEL_LEARN: f64 = 3.0;
const WHEEL_MAX: f64 = 60.0;

/// Control state: the five sliders (`s[TEMP]` is the relative value, or minus
/// mired for Kelvin, so larger is warmer either way) and the two Color Grading
/// wheels as cartesian (saturation x cos hue, saturation x sin hue).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Controls {
    s: [f64; 5],
    g: [[f64; 2]; 2],
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Mapping {
    kelvin: bool,
    /// Vibrance when saturation must rise (protects skin), Saturation when it must fall.
    vibrance: bool,
}

fn wheel(hue: f64, sat: f64) -> [f64; 2] {
    let r = hue.to_radians();
    [sat * r.cos(), sat * r.sin()]
}
fn polar(v: [f64; 2]) -> (f64, f64) {
    (v[1].atan2(v[0]).to_degrees().rem_euclid(360.0), len(v))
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
            g: WHEELS.map(|(hue, sat)| wheel(n(hue), n(sat))),
        }
    }
    /// Values as Lightroom stores them, clamped to each key's range.
    fn values(&self, u: &Controls) -> Map<String, Value> {
        let mut m = Map::new();
        for (i, sl) in SLIDERS.iter().enumerate() {
            let v = if i == TEMP && self.kelvin {
                (-1e6 / u.s[i].min(-20.0)).clamp(2000.0, 50000.0).round()
            } else {
                (u.s[i].clamp(-sl.range, sl.range) / sl.unit).round() * sl.unit
            };
            m.insert(self.key(i).into(), json!(v));
        }
        for (v, (hue, amount)) in u.g.iter().zip(WHEELS) {
            let (h, s) = polar(*v);
            let s = s.min(100.0).round();
            m.insert(
                hue.into(),
                json!(if s > 0.0 { h.round() % 360.0 } else { 0.0 }),
            );
            m.insert(amount.into(), json!(s));
        }
        m
    }
    /// Controls after a round trip through stored values (what Lightroom will hold).
    pub(crate) fn quantize(&self, u: &Controls) -> Controls {
        self.read(&Value::Object(self.values(u)))
    }
    /// Keys whose stored value differs from `base`, with the new value.
    pub(crate) fn diff(&self, u: &Controls, base: &Value) -> Map<String, Value> {
        self.values(u)
            .into_iter()
            .filter(|(k, v)| {
                let old = base[k.as_str()].as_f64().unwrap_or(0.0);
                v.as_f64().is_none_or(|v| (v - old).abs() > 1e-6)
            })
            .collect()
    }
}

/// Starting gains (metric change in Oklab x100 per control unit), sliders then
/// wheels. Rough priors; the loop replaces them with the response it measures.
fn priors(m: &Stats, map: &Mapping) -> [f64; 6] {
    [
        (0.231 * m.l[2]).max(3.0),
        0.25,
        0.06,
        0.05,
        (m.c * if map.vibrance { 0.007 } else { 0.01 }).max(0.02),
        0.06,
    ]
}

pub(crate) struct Loop {
    pub(crate) map: Mapping,
    goal: Stats,
    prior: [f64; 6],
    gains: [f64; 6],
    pub(crate) start: Controls,
    pub(crate) best: Controls,
    best_m: Stats,
    pub(crate) best_cost: f64,
    pub(crate) current: Controls,
    pending: Option<Controls>,
    damp: f64,
    pub(crate) writes: usize,
    pub(crate) rejected: usize,
    pub(crate) trace: Vec<f64>,
}

impl Loop {
    pub(crate) fn new(reference: &Stats, m0: Stats, settings: &Value, strength: f64) -> Self {
        let goal = goal(&m0, reference, strength);
        let kelvin = settings["Temperature"]
            .as_f64()
            .is_some_and(|t| t >= KELVIN_MIN);
        let map = Mapping::new(kelvin, m0.c < goal.c);
        let start = map.quantize(&map.read(settings));
        let prior = priors(&m0, &map);
        let cost = residual(&m0, &goal).cost();
        Loop {
            map,
            goal,
            prior,
            gains: prior,
            start,
            best: start,
            best_m: m0,
            best_cost: cost,
            current: start,
            pending: None,
            damp: 1.0,
            writes: 0,
            rejected: 0,
            trace: vec![cost],
        }
    }
    pub(crate) fn residual(&self) -> Residual {
        residual(&self.best_m, &self.goal)
    }
    /// The next controls to write, from the best state so far; None to stop.
    pub(crate) fn plan(&mut self) -> Option<Controls> {
        let r = self.residual();
        if self.writes >= ROUNDS || r.close() || self.damp < 0.2 {
            return None;
        }
        let next = self.step(&r);
        if next == self.best {
            return None;
        }
        self.pending = Some(next);
        Some(next)
    }
    fn step(&self, r: &Residual) -> Controls {
        let (g, k, b) = (&self.gains, self.damp, self.best);
        // Dead bands keep keys that already match untouched.
        let s = std::array::from_fn(|i| {
            let sl = &SLIDERS[i];
            if r.s[i].abs() < sl.band {
                b.s[i]
            } else {
                b.s[i] + (-r.s[i] / g[i] * k).clamp(-sl.step, sl.step)
            }
        });
        let grades = std::array::from_fn(|w| {
            let (cur, res) = (b.g[w], r.tint[w]);
            if len(res) < 1.5 && cur == self.start.g[w] {
                return cur;
            }
            let want = [-res[0], -res[1]];
            let amount = (len(want) / g[5] * k).min(WHEEL_STEP);
            let (h, s) = polar(add(cur, wheel(grading_hue(want), amount)));
            wheel(h, s.min(WHEEL_MAX))
        });
        self.map.quantize(&Controls { s, g: grades })
    }
    /// Record the measurement of the state written from the last plan.
    pub(crate) fn observe(&mut self, m: Stats) {
        let Some(u) = self.pending.take() else { return };
        self.writes += 1;
        self.current = u;
        let b = self.best;
        let (now, before) = (m.metrics(), self.best_m.metrics());
        for (i, sl) in SLIDERS.iter().enumerate() {
            self.learn(i, u.s[i] - b.s[i], now[i] - before[i], sl.learn);
        }
        // Grading: response along the direction of the wheel change.
        for w in 0..2 {
            let du = sub(u.g[w], b.g[w]);
            if len(du) >= WHEEL_LEARN {
                let dm = sub(
                    add(m.tint[w], m.wb),
                    add(self.best_m.tint[w], self.best_m.wb),
                );
                let dir = grading_dir(du);
                self.learn(5, len(du), dm[0] * dir[0] + dm[1] * dir[1], WHEEL_LEARN);
            }
        }
        let cost = residual(&m, &self.goal).cost();
        self.trace.push(cost);
        if cost < self.best_cost - 0.05 {
            self.best = u;
            self.best_m = m;
            self.best_cost = cost;
            self.damp = 1.0;
        } else {
            self.rejected += 1;
            self.damp *= 0.5;
        }
    }
    fn learn(&mut self, i: usize, du: f64, dm: f64, min: f64) {
        if du.abs() < min {
            return;
        }
        let g = dm / du;
        self.gains[i] = if g > 0.0 && dm.abs() > 0.3 {
            g.clamp(self.prior[i] / 5.0, self.prior[i] * 5.0)
        } else {
            // No or wrong-way response: be more careful with this control.
            (self.gains[i] * 2.0).min(self.prior[i] * 5.0)
        };
    }
}
/// Unit Oklab direction of a Color Grading wheel vector (inverse of `grading_hue`).
fn grading_dir(wheel_vec: [f64; 2]) -> [f64; 2] {
    let (hue, _) = polar(wheel_vec);
    // Search the Oklab hue whose grading hue is closest; 1 degree is enough.
    let mut best = (f64::MAX, [1.0, 0.0]);
    for i in 0..360 {
        let t = f64::from(i).to_radians();
        let d = [t.cos(), t.sin()];
        let e = (grading_hue(d) - hue + 540.0).rem_euclid(360.0) - 180.0;
        if e.abs() < best.0 {
            best = (e.abs(), d);
        }
    }
    best.1
}

/// Why a match deserves a look: content unlike the reference, no near-neutral
/// pixels to judge white balance by, or a large exposure change (stops).
fn reliability(target: &Stats, reference: &Stats, exposure_change: f64) -> Option<&'static str> {
    let hue = target
        .hue
        .iter()
        .zip(&reference.hue)
        .map(|(a, b)| (a - b).abs())
        .sum::<f64>()
        / 2.0;
    if hue > 0.5 || (target.l[2] - reference.l[2]).abs() > 30.0 {
        Some("content_differs")
    } else if target.neutral < 3.0 || reference.neutral < 3.0 {
        Some("no_neutrals")
    } else if exposure_change.abs() > 2.0 {
        Some("large_change")
    } else {
        None
    }
}

fn stats_json(s: &Stats) -> Value {
    json!({"l":s.l.map(r1),"c":r1(s.c),"wb":s.wb.map(r1),"sh":s.tint[0].map(r1),"hi":s.tint[1].map(r1),"neutral":r1(s.neutral)})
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

/// Fetch after a write until the bytes differ from the previous ones (a stale
/// SDK thumbnail would repeat them). None when they never changed.
async fn fetch_changed(
    jobs: &Jobs,
    catalog: &Value,
    photo: &str,
    before: &str,
) -> Result<Option<Fetched>> {
    for wait in std::iter::once(0).chain(STALE_WAIT_MS) {
        tokio::time::sleep(Duration::from_millis(wait)).await;
        if let Some(f) = fetch(jobs, catalog, photo, Some(before)).await? {
            return Ok(Some(f));
        }
    }
    Ok(None)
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
    let mut lp = Loop::new(reference, initial.clone(), &base, o.strength);
    let mut detail = Map::new();
    if o.suggest {
        let r = lp.residual();
        let proposal = lp
            .plan()
            .map(|u| lp.map.diff(&u, &base))
            .unwrap_or_default();
        row.insert("proposed".into(), Value::Object(proposal));
        row.insert("left".into(), r.public());
    } else {
        let (mut settings, mut hash, mut stats) = (base.clone(), hash, initial.clone());
        let mut stale = false;
        while let Some(u) = lp.plan() {
            let values = lp.map.diff(&u, &settings);
            let safety = if lp.writes == 0 {
                o.first.clone()
            } else {
                guard(&settings, &values)
            };
            write(jobs, catalog, &photo_ref, values.clone(), safety).await?;
            match fetch_changed(jobs, catalog, &photo_ref, &hash).await? {
                Some(f) => {
                    // Judge the state Lightroom holds, should it have rounded a value;
                    // edits by someone else are caught by expected_settings on the next write.
                    if !holds(&f.settings, &values) {
                        lp.pending = Some(lp.map.quantize(&lp.map.read(&f.settings)));
                    }
                    lp.observe(f.stats.clone());
                    (settings, hash, stats) = (f.settings, f.hash, f.stats);
                }
                None => {
                    // The write happened but no new pixels arrived: stop, keep it, say so.
                    lp.current = u;
                    lp.best = u;
                    lp.writes += 1;
                    stale = true;
                    break;
                }
            }
        }
        let reverted = lp.current != lp.best;
        if reverted {
            let values = lp.map.diff(&lp.best, &settings);
            let safety = guard(&settings, &values);
            write(jobs, catalog, &photo_ref, values, safety).await?;
            lp.writes += 1;
        }
        row.insert("set".into(), Value::Object(lp.map.diff(&lp.best, &base)));
        row.insert("left".into(), lp.residual().public());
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
            detail.insert("reverted".into(), json!(reverted));
        }
    }
    if let Some(why) = reliability(&initial, reference, lp.best.s[0] - lp.start.s[0]) {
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
const KEY: &str = "left: difference to the reference in Oklab x100 (about 1 = just noticeable), color includes shadow/highlight tint; m: Oklab x100 statistics (l lightness p5/p25/p50/p75/p95, c chroma, wb balance a/b, sh/hi tint, neutral % near-neutral pixels) and cost per round";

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

    /// A synthetic scene: a lightness ramp, a grey card, a coloured patch and foliage.
    fn base(x: u32, y: u32) -> [f64; 3] {
        let ramp = 0.04 + 0.9 * f64::from(x) / 299.0;
        if y < 60 {
            [ramp; 3]
        } else if y < 120 {
            if x < 150 {
                [0.18, 0.18, 0.18]
            } else {
                [0.55, 0.2, 0.1]
            }
        } else if x < 150 {
            [0.08, 0.2, 0.05]
        } else {
            [0.3, 0.32, 0.36]
        }
    }
    /// Render the scene in linear light with gain, white-balance multipliers,
    /// contrast (around mid grey, in log space) and saturation.
    fn render(gain: f64, wb: [f64; 3], contrast: f64, sat: f64) -> RgbImage {
        let encode = |c: f64| {
            let c = c.clamp(0.0, 1.0);
            let v = if c <= 0.003_130_8 {
                12.92 * c
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            (v * 255.0).round() as u8
        };
        RgbImage::from_fn(300, 200, |x, y| {
            let p = base(x, y);
            let y_ = 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
            let p = p.map(|c| y_ + sat * (c - y_));
            let p: Vec<f64> = (0..3)
                .map(|i| {
                    let v = (p[i] * wb[i] * gain).max(1e-6);
                    0.18 * (v / 0.18).powf(contrast)
                })
                .collect();
            Rgb([encode(p[0]), encode(p[1]), encode(p[2])])
        })
    }
    const N: [f64; 3] = [1.0, 1.0, 1.0];

    #[test]
    fn oklab_round_trip_and_hues() {
        let lab = oklab(0.2, 0.4, 0.6);
        let back = linear(lab);
        assert!((back[0] - 0.2).abs() < 1e-6 && (back[2] - 0.6).abs() < 1e-6);
        assert!(oklab(1.0, 1.0, 1.0)[1].abs() < 1e-4);
        // +b is yellow-orange, -b blue.
        let warm = grading_hue([0.0, 1.0]);
        assert!((30.0..80.0).contains(&warm), "{warm}");
        let cool = grading_hue([0.0, -1.0]);
        assert!((190.0..240.0).contains(&cool), "{cool}");
        let d = grading_dir(wheel(warm, 30.0));
        assert!(d[1] > 0.95, "{d:?}");
    }

    #[test]
    fn measurement_recovers_exposure_cast_contrast_and_saturation() {
        let neutral = measure(&render(1.0, N, 1.0, 1.0));
        assert!(len(neutral.wb) < 1.5, "{:?}", neutral.wb);
        // One stop brighter: median lightness rises by roughly a sixth.
        let bright = measure(&render(2.0, N, 1.0, 1.0));
        let up = bright.l[2] - neutral.l[2];
        assert!((5.0..20.0).contains(&up), "{up}");
        // A warm cast moves the balance toward +b, a green cast toward -a.
        let warm = measure(&render(1.0, [1.15, 1.0, 0.8], 1.0, 1.0));
        assert!(warm.wb[1] - neutral.wb[1] > 2.0, "{:?}", warm.wb);
        let green = measure(&render(1.0, [0.85, 1.0, 0.85], 1.0, 1.0));
        assert!(green.wb[0] - neutral.wb[0] < -1.0, "{:?}", green.wb);
        // The balance follows the neutrals, not the coloured patches.
        assert!(warm.wb[1] - neutral.wb[1] < 12.0);
        // Contrast spreads the percentiles; saturation raises chroma.
        let hard = measure(&render(1.0, N, 1.4, 1.0));
        assert!((hard.l[4] - hard.l[0]) - (neutral.l[4] - neutral.l[0]) > 5.0);
        let vivid = measure(&render(1.0, N, 1.0, 1.6));
        assert!(vivid.c > neutral.c * 1.3, "{} {}", vivid.c, neutral.c);
        let flat = measure(&render(1.0, N, 1.0, 0.5));
        assert!(flat.c < neutral.c * 0.8);
        // Several references average.
        let both = combine(&[neutral.clone(), bright.clone()]);
        assert!((both.l[2] - (neutral.l[2] + bright.l[2]) / 2.0).abs() < 1e-9);
    }

    /// A fake Lightroom: sliders act non-linearly, with a per-photo response.
    struct Fake {
        k: f64,
        cast: [f64; 3],
        dark: f64,
        map: Mapping,
    }
    impl Fake {
        fn new(k: f64, cast: [f64; 3], dark: f64, kelvin: bool) -> Self {
            Fake {
                k,
                cast,
                dark,
                map: Mapping::new(kelvin, false),
            }
        }
        fn render(&self, u: &Controls) -> Stats {
            let [exp, con, temp, tint, sat] = u.s;
            let stops = (exp * self.k * 0.9).tanh() * 1.6 / self.k;
            // Kelvin: minus mired, neutral at 5500 K; relative: neutral at 0.
            let shift = if self.map.kelvin { temp + 182.0 } else { temp };
            let warm = (shift / 60.0).tanh() * 0.35 * self.k;
            let wb = [
                self.cast[0] * (1.0 + warm) * (1.0 + tint / 400.0),
                self.cast[1] * (1.0 - tint / 300.0),
                self.cast[2] * (1.0 - warm),
            ];
            let contrast = 1.0 + (con / 100.0 * self.k).tanh() * 0.5;
            let sat = 1.0 + (sat / 100.0).tanh() * if self.map.vibrance { 0.7 } else { 1.0 };
            measure(&render(
                self.dark * 2f64.powf(stops),
                wb,
                contrast,
                sat.max(0.0),
            ))
        }
    }

    fn run_loop(fake: &mut Fake, reference: &Stats, settings: &Value) -> Loop {
        let start = fake.map.read(settings);
        let mut lp = Loop::new(reference, fake.render(&start), settings, 1.0);
        fake.map = lp.map;
        while let Some(u) = lp.plan() {
            let before = lp.best_cost;
            lp.observe(fake.render(&u));
            // The best never gets worse.
            assert!(lp.best_cost <= before);
        }
        assert!(lp.writes <= ROUNDS);
        lp
    }

    #[test]
    fn closed_loop_converges_on_different_photos() {
        let reference = measure(&render(1.0, [1.08, 1.0, 0.9], 1.15, 1.25));
        let mut early = false;
        for (k, cast, dark) in [
            (1.0, [0.9, 1.0, 1.15], 0.5),
            (0.6, [1.0, 1.05, 1.0], 1.6),
            (1.5, [0.95, 1.0, 1.05], 0.8),
        ] {
            let settings = json!({"Temperature":5500,"Tint":0,"Exposure2012":0});
            let mut fake = Fake::new(k, cast, dark, true);
            let lp = run_loop(&mut fake, &reference, &settings);
            println!(
                "k={k}: cost {:?} writes {} rejected {}",
                lp.trace, lp.writes, lp.rejected
            );
            early |= lp.writes < ROUNDS;
            // A rejected last step leaves the photo away from the best state: the driver restores it.
            if lp.trace.last() > Some(&lp.best_cost) {
                assert!(lp.rejected > 0 && lp.current != lp.best);
            }
            assert!(lp.best_cost < lp.trace[0] * 0.5, "k={k}: {:?}", lp.trace);
            let set = lp.map.diff(&lp.best, &settings);
            assert!(
                set.contains_key("Exposure2012") && set.contains_key("Temperature"),
                "{set:?}"
            );
            // Only the tool's own nine keys are ever written.
            let own = lp.map.values(&lp.start);
            assert!(set.keys().all(|k| own.contains_key(k)) && own.len() == 9);
            // Kelvin stays in range; values are what Lightroom stores.
            let t = set["Temperature"].as_f64().unwrap();
            assert!((2000.0..=50000.0).contains(&t) && t.fract() == 0.0);
        }
        assert!(early, "one photo should stop before the round limit");
    }

    #[test]
    fn loop_stops_early_and_rejects_worse_steps() {
        let reference = measure(&render(1.0, N, 1.0, 1.0));
        // Already matching: no write at all.
        let settings = json!({"Temperature":0,"Tint":0});
        let mut same = Fake::new(1.0, N, 1.0, false);
        assert_eq!(run_loop(&mut same, &reference, &settings).writes, 0);
        // A renderer that answers every change the wrong way: no step is kept.
        let mut lp = Loop::new(
            &reference,
            measure(&render(0.5, N, 1.0, 1.0)),
            &settings,
            1.0,
        );
        let start = lp.best;
        let mut worse = 0.4;
        while lp.plan().is_some() {
            worse *= 0.8;
            lp.observe(measure(&render(worse, N, 1.0, 1.0)));
        }
        assert_eq!(lp.best, start);
        assert!(lp.rejected >= 1 && lp.current != lp.best);
        // Strength 0 asks for nothing.
        let mut none = Loop::new(
            &reference,
            measure(&render(0.5, [1.2, 1.0, 0.8], 1.0, 1.0)),
            &settings,
            0.0,
        );
        assert!(none.plan().is_none());
    }

    #[test]
    fn relative_white_balance_and_grading_keys() {
        let map = Mapping::new(false, false);
        let settings =
            json!({"Temperature":10,"SplitToningShadowHue":200,"SplitToningShadowSaturation":20});
        let u = map.read(&settings);
        assert!((u.s[TEMP] - 10.0).abs() < 1e-9);
        let mut next = u;
        next.s[TEMP] = 400.0;
        next.g[0] = wheel(30.0, 25.0);
        let d = map.diff(&next, &settings);
        assert_eq!(d["Temperature"], json!(100.0));
        assert_eq!(d["SplitToningShadowHue"], json!(30.0));
        assert_eq!(d["SplitToningShadowSaturation"], json!(25.0));
        assert!(!d.contains_key("Tint") && !d.contains_key("Exposure2012"));
        let kelvin = Mapping::new(true, true);
        let k = kelvin.read(&json!({"Temperature":5000}));
        assert_eq!(kelvin.values(&k)["Temperature"], json!(5000.0));
        assert!(kelvin.values(&k).contains_key("Vibrance"));
        // The validator's cutoff decides the representation.
        let at = |t: f64| {
            Loop::new(
                &Stats::default(),
                Stats::default(),
                &json!({"Temperature":t}),
                1.0,
            )
            .map
            .kelvin
        };
        assert!(!at(999.0) && at(1000.0));
    }

    #[test]
    fn different_content_is_flagged() {
        let reference = measure(&render(1.0, N, 1.0, 1.0));
        let red = measure(&RgbImage::from_fn(200, 100, |x, _| {
            Rgb([200, (x % 50) as u8 + 20, 30])
        }));
        assert!(reliability(&red, &reference, 0.0).is_some());
        assert_eq!(reliability(&reference, &reference, 0.0), None);
        assert_eq!(
            reliability(&reference, &reference, 2.5),
            Some("large_change")
        );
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
            .encode_image(&render(1.0, N, 1.0, 1.0))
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
}
