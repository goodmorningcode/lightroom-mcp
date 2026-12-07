//! Reference colour matching. Previews of the references and targets are
//! measured locally in Oklab (from sRGB); targets are moved toward the
//! reference with global Develop controls only, in a short closed loop that
//! re-measures after every write and never keeps a step that measured worse.
//! No image leaves the companion.
use crate::{config, contact_sheet, jobs::Jobs};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::RgbImage;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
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
const PREVIEW: u32 = 512;
/// Mean-shift bandwidth for colour balance, Oklab x100 units.
const SIGMA: f64 = 4.0;

fn slots() -> &'static Arc<tokio::sync::Semaphore> {
    static S: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    S.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(1)))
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
    sh: [f64; 2],
    hi: [f64; 2],
    /// Percent of colour-valid pixels within 5 units of `wb`.
    neutral: f64,
    /// Chroma-weighted hue histogram (6 bins, sums to 1): the content signature.
    hue: [f64; 6],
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
    let n = d[0].hypot(d[1]).max(1e-9);
    let rgb = linear([0.65, d[0] / n * 0.08, d[1] / n * 0.08]).map(|c| c.clamp(0.0, 1.0));
    let (max, min) = (
        rgb.iter().cloned().fold(0.0, f64::max),
        rgb.iter().cloned().fold(1.0, f64::min),
    );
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
            let (da, db) = (f64::from(p[0]) - c[0], f64::from(p[1]) - c[1]);
            let w = (-(da * da + db * db) / (2.0 * SIGMA * SIGMA)).exp();
            sa += w * f64::from(p[0]);
            sb += w * f64::from(p[1]);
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
    let mut sorted = lights.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    let pct = |v: &[f32], q: f64| {
        v.get(((v.len().max(1) - 1) as f64 * q).round() as usize)
            .map_or(0.0, |x| f64::from(*x))
    };
    let l = [0.05, 0.25, 0.5, 0.75, 0.95].map(|q| pct(&sorted, q));
    let mut chroma = colour.iter().map(|p| p[1].hypot(p[2])).collect::<Vec<_>>();
    chroma.sort_unstable_by(f32::total_cmp);
    let kept = &chroma[..(chroma.len() as f64 * 0.98).ceil() as usize];
    let c = kept.iter().map(|&x| f64::from(x)).sum::<f64>() / kept.len().max(1) as f64;
    let ab = |keep: &dyn Fn(f32) -> bool| {
        colour
            .iter()
            .filter(|p| keep(p[0]))
            .map(|p| [p[1], p[2]])
            .collect::<Vec<_>>()
    };
    let mids = ab(&|l| (15.0..=95.0).contains(&l));
    let wb = mean_shift(&mids, [0.0, 0.0]);
    let (q1, q3) = (l[1] as f32, l[3] as f32);
    let shadow = mean_shift(&ab(&|l| l <= q1), wb);
    let high = mean_shift(&ab(&|l| l >= q3), wb);
    let near = mids
        .iter()
        .filter(|p| (f64::from(p[0]) - wb[0]).hypot(f64::from(p[1]) - wb[1]) < 5.0)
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
        sh: [shadow[0] - wb[0], shadow[1] - wb[1]],
        hi: [high[0] - wb[0], high[1] - wb[1]],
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
        sh: std::array::from_fn(|i| avg(&|s| s.sh[i])),
        hi: std::array::from_fn(|i| avg(&|s| s.hi[i])),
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
        sh: std::array::from_fn(|i| mix(target.sh[i], reference.sh[i])),
        hi: std::array::from_fn(|i| mix(target.hi[i], reference.hi[i])),
        ..reference.clone()
    }
}

/// Measured minus goal.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Residual {
    tone: f64,
    spread: f64,
    wb: [f64; 2],
    c: f64,
    sh: [f64; 2],
    hi: [f64; 2],
}
fn residual(m: &Stats, g: &Stats) -> Residual {
    Residual {
        tone: m.l[2] - g.l[2],
        spread: (m.l[4] - m.l[0]) - (g.l[4] - g.l[0]),
        wb: [m.wb[0] - g.wb[0], m.wb[1] - g.wb[1]],
        c: m.c - g.c,
        sh: [m.sh[0] - g.sh[0], m.sh[1] - g.sh[1]],
        hi: [m.hi[0] - g.hi[0], m.hi[1] - g.hi[1]],
    }
}
fn len(v: [f64; 2]) -> f64 {
    v[0].hypot(v[1])
}
impl Residual {
    /// One number to minimise: roughly "just noticeable differences".
    pub(crate) fn cost(&self) -> f64 {
        (self.tone.powi(2)
            + (self.spread / 2.0).powi(2)
            + len(self.wb).powi(2)
            + self.c.powi(2)
            + 0.5 * (len(self.sh).powi(2) + len(self.hi).powi(2)))
        .sqrt()
    }
    fn close(&self) -> bool {
        self.tone.abs() < 1.5
            && self.spread.abs() < 3.0
            && len(self.wb) < 1.0
            && self.c.abs() < 1.0
            && len(self.sh) < 1.5
            && len(self.hi) < 1.5
    }
    /// Compact public form: tone, contrast, colour balance (tonal tint included), saturation.
    fn public(&self) -> Value {
        let r1 = |v: f64| (v * 10.0).round() / 10.0;
        let colour =
            (len(self.wb).powi(2) + 0.5 * (len(self.sh).powi(2) + len(self.hi).powi(2))).sqrt();
        json!([r1(self.tone), r1(self.spread), r1(colour), r1(self.c)])
    }
}

/// Control state. `temp` is the relative value, or minus mired for Kelvin
/// (so that larger is warmer either way); grades are Color Grading wheels as
/// cartesian (saturation x cos hue, saturation x sin hue).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Controls {
    exp: f64,
    con: f64,
    temp: f64,
    tint: f64,
    sat: f64,
    sh: [f64; 2],
    hi: [f64; 2],
}

/// Which keys this tool may write; nothing else is ever touched.
#[cfg(test)]
pub(crate) const KEYS: [&str; 10] = [
    "Exposure2012",
    "Contrast2012",
    "Temperature",
    "Tint",
    "Vibrance",
    "Saturation",
    "SplitToningShadowHue",
    "SplitToningShadowSaturation",
    "SplitToningHighlightHue",
    "SplitToningHighlightSaturation",
];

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
    pub(crate) fn read(&self, s: &Value) -> Controls {
        let n = |k: &str| s[k].as_f64().unwrap_or(0.0);
        let temp = n("Temperature");
        Controls {
            exp: n("Exposure2012"),
            con: n("Contrast2012"),
            temp: if self.kelvin {
                -1e6 / temp.max(1000.0)
            } else {
                temp
            },
            tint: n("Tint"),
            sat: n(if self.vibrance {
                "Vibrance"
            } else {
                "Saturation"
            }),
            sh: wheel(n("SplitToningShadowHue"), n("SplitToningShadowSaturation")),
            hi: wheel(
                n("SplitToningHighlightHue"),
                n("SplitToningHighlightSaturation"),
            ),
        }
    }
    /// Values as Lightroom stores them, clamped to each key's range.
    fn values(&self, u: &Controls) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(
            "Exposure2012".into(),
            json!((u.exp.clamp(-5.0, 5.0) * 100.0).round() / 100.0),
        );
        m.insert(
            "Contrast2012".into(),
            json!(u.con.clamp(-100.0, 100.0).round()),
        );
        let temp = if self.kelvin {
            (-1e6 / u.temp.min(-20.0)).clamp(2000.0, 50000.0).round()
        } else {
            u.temp.clamp(-100.0, 100.0).round()
        };
        m.insert("Temperature".into(), json!(temp));
        m.insert("Tint".into(), json!(u.tint.clamp(-150.0, 150.0).round()));
        let sat = if self.vibrance {
            "Vibrance"
        } else {
            "Saturation"
        };
        m.insert(sat.into(), json!(u.sat.clamp(-100.0, 100.0).round()));
        for (v, hue, amount) in [
            (u.sh, "SplitToningShadowHue", "SplitToningShadowSaturation"),
            (
                u.hi,
                "SplitToningHighlightHue",
                "SplitToningHighlightSaturation",
            ),
        ] {
            let (h, s) = polar(v);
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

/// Starting gains: metric change (Oklab x100) per control unit. Rough priors;
/// the loop replaces them with the response it measures on each photo.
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
const STEP: [f64; 6] = [1.5, 40.0, 40.0, 40.0, 40.0, 30.0];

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
        let kelvin = settings["Temperature"].as_f64().is_some_and(|t| t > 200.0);
        let map = Mapping {
            kelvin,
            vibrance: m0.c < goal.c,
        };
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
        let move_by = |res: f64, band: f64, gain: f64, limit: f64| {
            if res.abs() < band {
                0.0
            } else {
                (-res / gain * k).clamp(-limit, limit)
            }
        };
        let grade = |cur: [f64; 2], res: [f64; 2], touched: bool| {
            if len(res) < 1.5 && !touched {
                return cur;
            }
            let want = [-res[0], -res[1]];
            let amount = (len(want) / g[5] * k).min(STEP[5]);
            let d = wheel(grading_hue(want), amount);
            let next = [cur[0] + d[0], cur[1] + d[1]];
            // Never push a wheel past 60: beyond that the tint becomes a look.
            let (h, s) = polar(next);
            wheel(h, s.min(60.0))
        };
        let next = Controls {
            exp: b.exp + move_by(r.tone, 0.8, g[0], STEP[0]),
            con: b.con + move_by(r.spread, 2.0, g[1], STEP[1]),
            temp: b.temp + move_by(r.wb[1], 0.6, g[2], STEP[2]),
            tint: b.tint + move_by(r.wb[0], 0.6, g[3], STEP[3]),
            sat: b.sat + move_by(r.c, 0.6, g[4], STEP[4]),
            sh: grade(b.sh, r.sh, b.sh != self.start.sh),
            hi: grade(b.hi, r.hi, b.hi != self.start.hi),
        };
        self.map.quantize(&next)
    }
    /// Record the measurement of the state written from the last plan.
    pub(crate) fn observe(&mut self, m: Stats) {
        let Some(u) = self.pending.take() else { return };
        self.writes += 1;
        self.current = u;
        let (b, bm) = (self.best, self.best_m.clone());
        let scalar = [
            (u.exp - b.exp, m.l[2] - bm.l[2], 0.05),
            (u.con - b.con, (m.l[4] - m.l[0]) - (bm.l[4] - bm.l[0]), 3.0),
            (u.temp - b.temp, m.wb[1] - bm.wb[1], 3.0),
            (u.tint - b.tint, m.wb[0] - bm.wb[0], 3.0),
            (u.sat - b.sat, m.c - bm.c, 3.0),
        ];
        for (i, (du, dm, min)) in scalar.into_iter().enumerate() {
            self.learn(i, du, dm, min);
        }
        // Grading: response along the direction of the wheel change.
        for (du, dm) in [
            (sub(u.sh, b.sh), sub(add(m.sh, m.wb), add(bm.sh, bm.wb))),
            (sub(u.hi, b.hi), sub(add(m.hi, m.wb), add(bm.hi, bm.wb))),
        ] {
            if len(du) >= 3.0 {
                let dir = grading_dir(du);
                let along = dm[0] * dir[0] + dm[1] * dir[1];
                self.learn(5, len(du), along, 3.0);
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
fn add(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}
fn sub(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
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
/// pixels to judge white balance by, or a very large change.
fn reliability(
    target: &Stats,
    reference: &Stats,
    start: &Controls,
    best: &Controls,
) -> Option<&'static str> {
    let hue = target
        .hue
        .iter()
        .zip(&reference.hue)
        .map(|(a, b)| (a - b).abs())
        .sum::<f64>()
        / 2.0;
    if hue > 0.5 || (target.l[2] - reference.l[2]).abs() > 30.0 {
        Some("content")
    } else if target.neutral < 3.0 || reference.neutral < 3.0 {
        Some("neutrals")
    } else if (best.exp - start.exp).abs() > 2.0 {
        Some("extreme")
    } else {
        None
    }
}

fn stats_json(s: &Stats) -> Value {
    let r = |v: f64| (v * 10.0).round() / 10.0;
    json!({"l":s.l.map(r),"c":r(s.c),"wb":s.wb.map(r),"sh":s.sh.map(r),"hi":s.hi.map(r),"neutral":r(s.neutral)})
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
    decode(&bytes)
        .with_context(|| format!("REFERENCE_UNREADABLE: {shown} could not be decoded as JPEG"))
}

fn decode(bytes: &[u8]) -> Result<RgbImage> {
    let (pixels, profile) = contact_sheet::decode_profiled(bytes)?;
    match profile {
        Some(p) => {
            crate::preview_cache::to_srgb(&pixels, &moxcms::ColorProfile::new_from_slice(&p)?)
        }
        None => Ok(pixels),
    }
}

struct Fetched {
    photo_ref: String,
    stats: Stats,
    settings: Value,
    sha: String,
}

async fn fetch(jobs: &Jobs, catalog: &Value, photo: &str) -> Result<Fetched> {
    let mut v = crate::preview_cache::race_call(
        jobs,
        "_comparison_preview",
        json!({"catalog_id":catalog,"photo_id":photo,"size":PREVIEW,"mode":"auto"}),
        90,
    )
    .await?;
    ensure!(
        v["image"]["mime_type"] == "image/jpeg",
        "PREVIEW_FAILED: no preview for {photo}"
    );
    let bytes = STANDARD.decode(
        v["image"]["data"]
            .as_str()
            .context("PREVIEW_FAILED: no image data")?,
    )?;
    let photo_ref = v["photo_ref"]
        .as_str()
        .context("Missing photo_ref")?
        .to_owned();
    let settings = v["settings"].take();
    ensure!(settings.is_object(), "Missing Develop settings");
    let sha = format!("{:x}", Sha256::digest(&bytes));
    let stats = tokio::task::spawn_blocking(move || decode(&bytes).map(|p| measure(&p))).await??;
    Ok(Fetched {
        photo_ref,
        stats,
        settings,
        sha,
    })
}

/// Fetch after a write until the pixels differ from the previous ones (a stale
/// cache or thumbnail would repeat them). None when they never changed.
async fn fetch_changed(
    jobs: &Jobs,
    catalog: &Value,
    photo: &str,
    before: &str,
) -> Result<Option<Fetched>> {
    for attempt in 0..5 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
        let f = fetch(jobs, catalog, photo).await?;
        if f.sha != before {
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

/// Readback must hold exactly what was written, else someone else edited.
fn holds(settings: &Value, wanted: &Map<String, Value>) -> bool {
    wanted.iter().all(|(k, v)| {
        let (a, b) = (settings[k.as_str()].as_f64(), v.as_f64());
        matches!((a, b), (Some(a), Some(b)) if (a - b).abs() < 0.011)
    })
}

fn expected(settings: &Value, keys: &Map<String, Value>) -> Value {
    Value::Object(
        keys.keys()
            .map(|k| (k.clone(), settings[k.as_str()].clone()))
            .collect(),
    )
}

struct Options {
    strength: f64,
    suggest: bool,
    detail: bool,
    snapshot: Option<Value>,
    expected: Option<Value>,
}

async fn target(
    jobs: &Jobs,
    catalog: &Value,
    photo: &str,
    reference: &Stats,
    o: &Options,
) -> Result<Map<String, Value>> {
    let first = fetch(jobs, catalog, photo).await?;
    let initial = first.stats.clone();
    let mut row = Map::new();
    row.insert("photo_ref".into(), json!(first.photo_ref));
    let mut lp = Loop::new(reference, first.stats.clone(), &first.settings, o.strength);
    let base = first.settings.clone();
    let mut detail = json!({"before":stats_json(&first.stats),"reference":stats_json(reference)});
    if o.suggest {
        let r = lp.residual();
        let proposal = match lp.plan() {
            Some(u) => lp.map.diff(&u, &base),
            None => Map::new(),
        };
        row.insert("proposed".into(), Value::Object(proposal));
        row.insert("r".into(), r.public());
    } else {
        let photo = first.photo_ref.clone();
        let mut last = first;
        let mut stale = false;
        while let Some(u) = lp.plan() {
            let values = lp.map.diff(&u, &last.settings);
            let mut safety = Map::new();
            if lp.writes == 0 {
                if let Some(s) = &o.snapshot {
                    safety.insert("snapshot".into(), s.clone());
                }
                if let Some(e) = &o.expected {
                    safety.insert("expected_settings".into(), e.clone());
                }
            } else {
                // One snapshot per match; later rounds guard against concurrent edits.
                safety.insert("snapshot".into(), json!(false));
                safety.insert(
                    "expected_settings".into(),
                    expected(&last.settings, &values),
                );
            }
            write(jobs, catalog, &photo, values.clone(), safety).await?;
            match fetch_changed(jobs, catalog, &photo, &last.sha).await? {
                Some(f) => {
                    // Judge the state Lightroom holds, should it have rounded a value;
                    // edits by someone else are caught by expected_settings on the next write.
                    if !holds(&f.settings, &values) {
                        lp.pending = Some(lp.map.quantize(&lp.map.read(&f.settings)));
                    }
                    lp.observe(f.stats.clone());
                    last = f;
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
        let mut reverted = false;
        if lp.current != lp.best {
            let values = lp.map.diff(&lp.best, &last.settings);
            let mut safety = Map::new();
            safety.insert("snapshot".into(), json!(false));
            safety.insert(
                "expected_settings".into(),
                expected(&last.settings, &values),
            );
            write(jobs, catalog, &photo, values, safety).await?;
            lp.writes += 1;
            reverted = true;
        }
        row.insert("set".into(), Value::Object(lp.map.diff(&lp.best, &base)));
        row.insert("r".into(), lp.residual().public());
        row.insert("n".into(), json!(lp.writes));
        if stale {
            row.insert("stale".into(), json!(true));
        }
        if o.detail {
            detail["after"] = stats_json(&last.stats);
            detail["cost"] = json!(
                lp.trace
                    .iter()
                    .map(|c| (c * 10.0).round() / 10.0)
                    .collect::<Vec<_>>()
            );
            detail["rejected"] = json!(lp.rejected);
            detail["reverted"] = json!(reverted);
        }
    }
    if let Some(why) = reliability(&initial, reference, &lp.start, &lp.best) {
        row.insert("unreliable".into(), json!(why));
    }
    if o.detail {
        row.insert("m".into(), detail);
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

const KEY: &str = "r: remaining difference to the reference [tone, contrast, colour balance, saturation] in Oklab x100 (about 1 = just noticeable); set: keys changed with final values; n: History steps; unreliable: content (scene unlike the reference), neutrals (no near-neutral pixels to judge white balance) or extreme (large change): look before relying on it; stale: preview did not refresh, result unmeasured";

pub async fn run(jobs: &Jobs, args: Value) -> Result<Value> {
    let _permit = slots()
        .clone()
        .try_acquire_owned()
        .context("BUSY: a reference match is already running")?;
    let catalog = args["catalog_id"].clone();
    let list = |k: &str| args[k].as_array().cloned().unwrap_or_default();
    let (targets, ref_ids, files) = (
        list("photo_ids"),
        list("reference_ids"),
        list("reference_files"),
    );
    ensure!(
        (1..=MAX_TARGETS).contains(&targets.len()),
        "photo_ids must hold 1..{MAX_TARGETS} references"
    );
    ensure!(
        (1..=MAX_REFS).contains(&(ref_ids.len() + files.len())),
        "Give 1..{MAX_REFS} references in reference_ids and/or reference_files"
    );
    let mut measured = Vec::new();
    for f in &files {
        let path = config::authorized_path(
            f.as_str().context("reference_files holds paths")?,
            &jobs.config.allowed_roots,
        )?;
        measured.push(
            tokio::task::spawn_blocking(move || read_reference(&path).map(|p| measure(&p)))
                .await??,
        );
    }
    let mut reference_refs = Vec::new();
    for r in &ref_ids {
        let f = fetch(
            jobs,
            &catalog,
            r.as_str().context("reference_ids holds photo references")?,
        )
        .await?;
        reference_refs.push(f.photo_ref);
        measured.push(f.stats);
    }
    let reference = combine(&measured);
    let options = Options {
        strength: args["strength"].as_f64().unwrap_or(100.0).clamp(0.0, 100.0) / 100.0,
        suggest: args["suggest_only"] == true,
        detail: args["detail"] == true,
        snapshot: args.get("snapshot").cloned(),
        expected: args.get("expected_settings").cloned(),
    };
    let mut rows = Vec::new();
    let mut stopped = None;
    for t in &targets {
        let photo = t.as_str().context("photo_ids holds photo references")?;
        if stopped.is_some() {
            rows.push(Map::from_iter([
                ("photo_ref".into(), json!(photo)),
                ("status".into(), json!("unattempted")),
            ]));
            continue;
        }
        let row = if reference_refs
            .iter()
            .any(|r| r == photo || r.rsplit(':').next() == Some(photo))
        {
            Err(anyhow::anyhow!("SKIPPED: photo is one of the references"))
        } else {
            target(jobs, &catalog, photo, &reference, &options).await
        };
        match row {
            Ok(r) => rows.push(r),
            Err(e) => {
                let message = e.to_string();
                rows.push(Map::from_iter([
                    ("photo_ref".into(), json!(photo)),
                    ("status".into(), json!("failed")),
                    ("error".into(), json!(message)),
                ]));
                // Photos are independent; only a lost connection stops the batch.
                if message.contains(crate::bridge::NOT_CONNECTED) {
                    stopped = Some(message);
                }
            }
        }
    }
    let mut out = json!({"key":KEY,"results":group(rows)});
    if options.suggest {
        out["suggest_only"] = json!(true);
    }
    if stopped.is_some() {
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
        // +b is yellow-orange, -b blue, +a red-magenta.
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
        assert!(
            neutral.wb[0].abs() < 1.5 && neutral.wb[1].abs() < 1.5,
            "{:?}",
            neutral.wb
        );
        // One stop brighter: median lightness rises by roughly a sixth.
        let bright = measure(&render(2.0, N, 1.0, 1.0));
        let up = bright.l[2] - neutral.l[2];
        assert!((5.0..20.0).contains(&up), "{up}");
        // A warm cast moves the balance toward +b, a green cast toward -a.
        let warm = measure(&render(1.0, [1.15, 1.0, 0.8], 1.0, 1.0));
        assert!(warm.wb[1] - neutral.wb[1] > 2.0, "{:?}", warm.wb);
        let green = measure(&render(1.0, [0.85, 1.0, 0.85], 1.0, 1.0));
        assert!(
            green.wb[0] - neutral.wb[0] < -1.0,
            "{:?} {:?}",
            green.wb,
            neutral.wb
        );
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
        writes: usize,
    }
    impl Fake {
        fn render(&self, u: &Controls) -> Stats {
            let stops = (u.exp * self.k * 0.9).tanh() * 1.6 / self.k;
            // Kelvin: minus mired, neutral at 5500 K; relative: neutral at 0.
            let shift = if self.map.kelvin {
                u.temp + 182.0
            } else {
                u.temp
            };
            let warm = (shift / 60.0).tanh() * 0.35 * self.k;
            let wb = [
                self.cast[0] * (1.0 + warm) * (1.0 + u.tint / 400.0),
                self.cast[1] * (1.0 - u.tint / 300.0),
                self.cast[2] * (1.0 - warm),
            ];
            let contrast = 1.0 + (u.con / 100.0 * self.k).tanh() * 0.5;
            let sat = 1.0 + (u.sat / 100.0).tanh() * if self.map.vibrance { 0.7 } else { 1.0 };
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
        let mut costs = vec![lp.best_cost];
        while let Some(u) = lp.plan() {
            fake.writes += 1;
            let before = lp.best_cost;
            lp.observe(fake.render(&u));
            // The best never gets worse.
            assert!(lp.best_cost <= before);
            costs.push(lp.best_cost);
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
            let mut fake = Fake {
                k,
                cast,
                dark,
                map: Mapping {
                    kelvin: true,
                    vibrance: true,
                },
                writes: 0,
            };
            let lp = run_loop(&mut fake, &reference, &settings);
            early |= lp.writes < ROUNDS;
            // A rejected last step leaves the photo away from the best state: the driver restores it.
            if lp.trace.last() > Some(&lp.best_cost) {
                assert!(lp.rejected > 0 && lp.current != lp.best);
            }
            let first = lp.trace[0];
            println!(
                "k={k}: cost {:?} writes {} rejected {}",
                lp.trace, lp.writes, lp.rejected
            );
            assert!(lp.best_cost < first * 0.5, "k={k}: {:?}", lp.trace);
            let set = lp.map.diff(&lp.best, &settings);
            assert!(
                set.contains_key("Exposure2012") && set.contains_key("Temperature"),
                "{set:?}"
            );
            assert!(set.keys().all(|k| KEYS.contains(&k.as_str())));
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
        let mut same = Fake {
            k: 1.0,
            cast: N,
            dark: 1.0,
            map: Mapping {
                kelvin: false,
                vibrance: false,
            },
            writes: 0,
        };
        let lp = run_loop(&mut same, &reference, &settings);
        assert_eq!((lp.writes, same.writes), (0, 0));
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
        let map = Mapping {
            kelvin: false,
            vibrance: false,
        };
        let settings =
            json!({"Temperature":10,"SplitToningShadowHue":200,"SplitToningShadowSaturation":20});
        let u = map.read(&settings);
        assert!((u.temp - 10.0).abs() < 1e-9);
        let mut next = u;
        next.temp = 400.0;
        next.sh = wheel(30.0, 25.0);
        let d = map.diff(&next, &settings);
        assert_eq!(d["Temperature"], json!(100.0));
        assert_eq!(d["SplitToningShadowHue"], json!(30.0));
        assert_eq!(d["SplitToningShadowSaturation"], json!(25.0));
        assert!(!d.contains_key("Tint") && !d.contains_key("Exposure2012"));
        let kelvin = Mapping {
            kelvin: true,
            vibrance: true,
        };
        let k = kelvin.read(&json!({"Temperature":5000}));
        assert_eq!(kelvin.values(&k)["Temperature"], json!(5000.0));
    }

    #[test]
    fn different_content_is_flagged() {
        let reference = measure(&render(1.0, N, 1.0, 1.0));
        let red = measure(&RgbImage::from_fn(200, 100, |x, _| {
            Rgb([200, (x % 50) as u8 + 20, 30])
        }));
        let u = Mapping {
            kelvin: false,
            vibrance: false,
        }
        .read(&json!({}));
        assert!(reliability(&red, &reference, &u, &u).is_some());
        assert_eq!(reliability(&reference, &reference, &u, &u), None);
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
            Map::from_iter([("photo_ref".into(), json!(p)), ("n".into(), json!(n))])
        };
        let out = group(vec![row("1", 0), row("2", 0), row("3", 1)]);
        assert_eq!(
            out,
            vec![
                json!({"n":0,"photos":["1","2"]}),
                json!({"n":1,"photos":["3"]})
            ]
        );
    }
}
