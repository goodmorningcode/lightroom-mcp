//! Objective exposure, focus, near-duplicate and scene measures from cached
//! previews. Each preview JPEG is decoded once; every measure comes from one
//! pass over a fixed-size working image plus EXIF facts that arrive in the
//! same plugin request as the thumbnails.
use crate::{
    config::{self, private_dir},
    contact_sheet::{PageArtifacts, checked_file, decode_profiled},
    jobs::Jobs,
};
use anyhow::{Context, Result, ensure};
use image::RgbImage;
use serde_json::{Map, Value, json};
use std::{
    path::Path,
    sync::{Arc, OnceLock},
};

/// Long edge of the working image; previews larger than this are downsampled.
pub(crate) const WORK_EDGE: u32 = 512;
/// A channel value at or above this is clipped white, at or below `BLACK` clipped black.
const WHITE: u8 = 250;
const BLACK: u8 = 4;
/// Verdict thresholds, in percent of pixels or 0-100 luminance.
const CLIP_HIGH_PCT: f64 = 2.0;
const CLIP_LOW_PCT: f64 = 8.0;
const DARK_MEAN: f64 = 25.0;
const BRIGHT_MEAN: f64 = 75.0;
/// Hashes at most this many bits apart (of 64) are near-duplicates.
pub(crate) const DUP_BITS: u32 = 10;
/// Focus grid (GRID x GRID regions) and signature grid (SIG x SIG cells).
const GRID: usize = 4;
const SIG: usize = 3;
/// Scene breaks: time gap above max(GAP_MIN, min(GAP_MAX, GAP_FACTOR x median gap)),
/// a camera change, or a signature distance between neighbours above SCENE_DIST.
const GAP_MIN: f64 = 60.0;
const GAP_MAX: f64 = 300.0;
const GAP_FACTOR: f64 = 8.0;
const SCENE_DIST: f64 = 20.0;
/// Edit groups: signature distance to the group's first photo at most GROUP_DIST, and
/// EV100 within GROUP_EV stops, or without EXIF mean luminance within GROUP_LUMA and
/// histograms overlapping by at least 100 - GROUP_HIST percent.
const GROUP_DIST: f64 = 10.0;
const GROUP_EV: f64 = 1.5;
const GROUP_LUMA: f64 = 8.0;
const GROUP_HIST: f64 = 30.0;
const CHUNK: usize = 36;
const COL_KEY: &str = "col: t tone percentiles 1/5/25/50/75/95/99 in curve units (0-255); c mean chroma; n neutrals dark/mid/light [share %, a, b] (a +magenta −green, b +yellow −blue); h red, orange, yellow, green, cyan, blue, purple [share %, L, chroma, hue°]; 0 = under 1%";

fn slots() -> &'static Arc<tokio::sync::Semaphore> {
    static S: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    S.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(1)))
}

#[derive(Debug, Clone)]
pub(crate) struct Metrics {
    mean: f64,
    median: f64,
    /// Luminance standard deviation and 2nd percentile, 0-100 scale.
    sd: f64,
    p2: f64,
    black: f64,
    white: f64,
    hist: [f64; 8],
    /// Laplacian variance of the whole frame and of the sharpest grid cell.
    focus: f64,
    peak: f64,
    hash: u64,
    /// Per signature cell: luminance relative to the frame mean (x100, exposure
    /// independent), and opponent chroma a = R-G, b = (R+G)/2-B, also relative to
    /// the frame mean so that exposure brackets keep their signature.
    layout: [f64; SIG * SIG],
    chroma: [[f64; 2]; SIG * SIG],
    /// Compact colour readout, only when asked for.
    col: Option<Value>,
}

/// EXIF facts read by the plugin in the thumbnail request.
#[derive(Debug, Clone, Default)]
pub(crate) struct Facts {
    time: Option<f64>,
    ev: Option<f64>,
    camera: Option<String>,
    edited: bool,
}

impl Facts {
    fn from_cell(v: &Value) -> Self {
        let num = |k: &str| v[k].as_f64().filter(|n| n.is_finite());
        let ev = match (num("f"), num("ss"), num("iso")) {
            (Some(f), Some(t), Some(iso)) if f > 0.0 && t > 0.0 && iso > 0.0 => {
                Some((f * f / t).log2() - (iso / 100.0).log2())
            }
            _ => None,
        };
        Facts {
            time: num("t"),
            ev,
            camera: v["cam"].as_str().map(str::to_owned),
            edited: v["ed"] == true,
        }
    }
}

pub(crate) type Row = Result<(Metrics, Facts), String>;

fn r1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Measure one decoded preview. Pure and allocation-light: one luminance buffer.
pub(crate) fn measure(pixels: &RgbImage) -> Metrics {
    let (w0, h0) = pixels.dimensions();
    let resized;
    let img = if w0.max(h0) > WORK_EDGE {
        let scale = WORK_EDGE as f64 / w0.max(h0) as f64;
        let w = ((w0 as f64 * scale).round() as u32).max(1);
        let h = ((h0 as f64 * scale).round() as u32).max(1);
        resized = shrink(pixels, w, h);
        &resized
    } else {
        pixels
    };
    let (w, h) = (img.width() as usize, img.height() as usize);
    let n = (w * h).max(1) as f64;
    let mut luma = vec![0f32; w * h];
    let mut counts = [0u32; 256];
    let mut black = [0u32; 3];
    let mut white = [0u32; 3];
    let mut sum = 0f64;
    let mut sig = [[0f64; 4]; SIG * SIG];
    for (y, row) in img.rows().enumerate() {
        let sy = (y * SIG / h).min(SIG - 1) * SIG;
        for (x, p) in row.enumerate() {
            for c in 0..3 {
                black[c] += u32::from(p[c] <= BLACK);
                white[c] += u32::from(p[c] >= WHITE);
            }
            let (r, g, b) = (f32::from(p[0]), f32::from(p[1]), f32::from(p[2]));
            let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            luma[y * w + x] = l;
            sum += f64::from(l);
            counts[(l + 0.5).min(255.0) as usize] += 1;
            let cell = &mut sig[sy + (x * SIG / w).min(SIG - 1)];
            cell[0] += f64::from(l);
            cell[1] += f64::from(r - g);
            cell[2] += f64::from((r + g) / 2.0 - b);
            cell[3] += 1.0;
        }
    }
    let mut hist = [0f64; 8];
    let mut median = 0usize;
    let mut seen = 0u32;
    let half = ((w * h) as u32).div_ceil(2);
    for (v, &c) in counts.iter().enumerate() {
        hist[v / 32] += f64::from(c);
        if seen < half {
            seen += c;
            median = v;
        }
    }
    let (mut sq, mut p2, mut below) = (0f64, None, 0u32);
    let lowest = ((w * h) as f64 * 0.02).ceil().max(1.0) as u32;
    for (v, &c) in counts.iter().enumerate() {
        sq += f64::from(c) * (v * v) as f64;
        below += c;
        if p2.is_none() && below >= lowest {
            p2 = Some(v);
        }
    }
    let sd = (sq / n - (sum / n).powi(2)).max(0.0).sqrt();
    let pct = |c: u32| f64::from(c) * 100.0 / n;
    // Laplacian variance overall and per grid cell (interior pixels only).
    let mut cells = [(0f64, 0f64, 0u32); GRID * GRID];
    if w >= 3 && h >= 3 {
        for y in 1..h - 1 {
            let row = y * w;
            let gy = (y * GRID / h).min(GRID - 1) * GRID;
            for x in 1..w - 1 {
                let i = row + x;
                let l = f64::from(
                    luma[i - 1] + luma[i + 1] + luma[i - w] + luma[i + w] - 4.0 * luma[i],
                );
                let cell = &mut cells[gy + (x * GRID / w).min(GRID - 1)];
                cell.0 += l;
                cell.1 += l * l;
                cell.2 += 1;
            }
        }
    }
    let variance = |s: f64, q: f64, c: u32| {
        if c == 0 {
            0.0
        } else {
            let m = s / f64::from(c);
            (q / f64::from(c) - m * m).max(0.0)
        }
    };
    let total = cells
        .iter()
        .fold((0.0, 0.0, 0), |a, c| (a.0 + c.0, a.1 + c.1, a.2 + c.2));
    let peak = cells
        .iter()
        .map(|c| variance(c.0, c.1, c.2))
        .fold(0.0, f64::max);
    let frame = (sum / n).max(10.0);
    Metrics {
        mean: sum / n / 2.55,
        median: median as f64 / 2.55,
        sd: sd / 2.55,
        p2: p2.unwrap_or(0) as f64 / 2.55,
        black: black.iter().map(|&c| pct(c)).fold(0.0, f64::max),
        white: white.iter().map(|&c| pct(c)).fold(0.0, f64::max),
        hist: hist.map(|c| c * 100.0 / n),
        focus: variance(total.0, total.1, total.2),
        peak,
        hash: dhash(&luma, w, h),
        layout: sig.map(|c| c[0] / c[3].max(1.0) / frame * 100.0),
        chroma: sig.map(|c| [c[1], c[2]].map(|v| v / c[3].max(1.0) / frame * 100.0)),
        col: None,
    }
}

/// Box-average downsample: every source pixel adds to the one output pixel it
/// falls in. One integer pass, several times faster than a filtered resize.
pub(crate) fn shrink(src: &RgbImage, w: u32, h: u32) -> RgbImage {
    let (sw, sh) = src.dimensions();
    let (w, h) = (w as usize, h as usize);
    let cols = (0..sw as usize)
        .map(|x| x * w / sw as usize)
        .collect::<Vec<_>>();
    let mut sums = vec![[0u32; 4]; w * h];
    for (y, row) in src.rows().enumerate() {
        let base = y * h / sh as usize * w;
        for (p, &x) in row.zip(&cols) {
            let s = &mut sums[base + x];
            s[0] += u32::from(p[0]);
            s[1] += u32::from(p[1]);
            s[2] += u32::from(p[2]);
            s[3] += 1;
        }
    }
    RgbImage::from_fn(w as u32, h as u32, |x, y| {
        let s = sums[y as usize * w + x as usize];
        let n = s[3].max(1);
        image::Rgb([0, 1, 2].map(|c| ((s[c] + n / 2) / n) as u8))
    })
}

/// Difference hash: 9x8 area means of luminance, one bit per horizontal step.
fn dhash(luma: &[f32], w: usize, h: usize) -> u64 {
    let mut cells = [0f32; 72];
    let mut counts = [0u32; 72];
    for y in 0..h {
        let row = (y * 8 / h.max(1)).min(7) * 9;
        for x in 0..w {
            let i = row + (x * 9 / w.max(1)).min(8);
            cells[i] += luma[y * w + x];
            counts[i] += 1;
        }
    }
    let mean = |i: usize| cells[i] / counts[i].max(1) as f32;
    let mut hash = 0u64;
    for y in 0..8 {
        for x in 0..8 {
            hash = hash << 1 | u64::from(mean(y * 9 + x) < mean(y * 9 + x + 1));
        }
    }
    hash
}

fn verdict(m: &Metrics) -> &'static str {
    if m.white > CLIP_HIGH_PCT {
        "clipped_highlights"
    } else if m.black > CLIP_LOW_PCT {
        "clipped_shadows"
    } else if m.mean < DARK_MEAN {
        "dark"
    } else if m.mean > BRIGHT_MEAN {
        "bright"
    } else {
        "balanced"
    }
}

/// Signature vector: relative layout then chroma, all on comparable 0-100 scales.
fn vector(m: &Metrics) -> [f64; SIG * SIG * 3] {
    let mut v = [0.0; SIG * SIG * 3];
    for i in 0..SIG * SIG {
        v[i] = m.layout[i];
        v[SIG * SIG + 2 * i] = m.chroma[i][0];
        v[SIG * SIG + 2 * i + 1] = m.chroma[i][1];
    }
    v
}

/// Mean absolute difference per cell of layout plus chroma (a and b).
fn distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f64>() / (SIG * SIG) as f64
}

fn same_light(a: &(Metrics, Facts), b: &(Metrics, Facts)) -> bool {
    if distance(&vector(&a.0), &vector(&b.0)) > GROUP_DIST {
        return false;
    }
    match (a.1.ev, b.1.ev) {
        (Some(x), Some(y)) => (x - y).abs() <= GROUP_EV,
        _ => {
            let overlap =
                a.0.hist
                    .iter()
                    .zip(&b.0.hist)
                    .map(|(x, y)| x.min(*y))
                    .sum::<f64>();
            (a.0.mean - b.0.mean).abs() <= GROUP_LUMA && overlap >= 100.0 - GROUP_HIST
        }
    }
}

/// Scenes in capture order, each a list of edit groups (indices into `rows`).
pub(crate) fn scenes(rows: &[Row]) -> Vec<Vec<Vec<usize>>> {
    let ok = |i: usize| rows[i].as_ref().ok();
    let mut order = (0..rows.len())
        .filter(|&i| ok(i).is_some())
        .collect::<Vec<_>>();
    let timed = order
        .iter()
        .all(|&i| ok(i).is_some_and(|p| p.1.time.is_some()));
    let time = |i: usize| ok(i).and_then(|p| p.1.time);
    if timed {
        order.sort_by(|&a, &b| {
            time(a)
                .partial_cmp(&time(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    let mut gaps = order
        .windows(2)
        .filter_map(|w| Some(time(w[1])? - time(w[0])?))
        .collect::<Vec<_>>();
    gaps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = gaps.get(gaps.len() / 2).copied().unwrap_or(0.0);
    let limit = (GAP_FACTOR * median).clamp(GAP_MIN, GAP_MAX);
    let mut out: Vec<Vec<Vec<usize>>> = Vec::new();
    let mut prev: Option<usize> = None;
    for &i in &order {
        let p = ok(i).expect("ordered rows are ok");
        let split = prev.is_none_or(|j| {
            let q = ok(j).expect("ordered rows are ok");
            let gap = match (p.1.time, q.1.time) {
                (Some(a), Some(b)) => (a - b).abs() > limit,
                _ => false,
            };
            let camera = matches!((&p.1.camera, &q.1.camera), (Some(a), Some(b)) if a != b);
            gap || camera || distance(&vector(&p.0), &vector(&q.0)) > SCENE_DIST
        });
        if split {
            out.push(Vec::new());
        }
        let scene = out.last_mut().expect("scene exists");
        match scene
            .iter_mut()
            .find(|g| same_light(ok(g[0]).expect("ok"), p))
        {
            Some(group) => group.push(i),
            None => scene.push(vec![i]),
        }
        prev = Some(i);
    }
    out
}

/// Member closest to the group's component-wise median signature, sharpest on ties.
fn representative(rows: &[Row], group: &[usize]) -> usize {
    let vectors = group
        .iter()
        .map(|&i| vector(&rows[i].as_ref().expect("ok").0))
        .collect::<Vec<_>>();
    let mut median = [0.0; SIG * SIG * 3];
    for (k, slot) in median.iter_mut().enumerate() {
        let mut column = vectors.iter().map(|v| v[k]).collect::<Vec<_>>();
        column.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        *slot = column[column.len() / 2];
    }
    let peak = |i: usize| rows[i].as_ref().map_or(0.0, |p| p.0.peak);
    let mut best = 0;
    for k in 1..group.len() {
        let (d, e) = (
            distance(&vectors[k], &median),
            distance(&vectors[best], &median),
        );
        if d < e - 1e-9 || ((d - e).abs() <= 1e-9 && peak(group[k]) > peak(group[best])) {
            best = k;
        }
    }
    group[best]
}

#[derive(Clone, Copy)]
pub(crate) struct Want {
    exposure: bool,
    sharpness: bool,
    duplicates: bool,
    scenes: bool,
    color: bool,
    detail: bool,
}

pub(crate) fn report(refs: &[Value], rows: &[Row], want: Want) -> Value {
    let ok = || rows.iter().filter_map(|r| r.as_ref().ok());
    let max_focus = ok().map(|m| m.0.focus).fold(0.0, f64::max);
    let max_peak = ok().map(|m| m.0.peak).fold(0.0, f64::max);
    let rel = |v: f64, max: f64| if max > 0.0 { v * 100.0 / max } else { 0.0 };
    let photos = refs
        .iter()
        .zip(rows)
        .map(|(r, row)| {
            let mut o = Map::new();
            match row {
                Err(e) => {
                    o.insert("st".into(), json!("not_ready"));
                    if want.detail {
                        o.insert("err".into(), json!(e));
                    }
                }
                Ok((m, f)) if want.detail => {
                    if want.exposure {
                        o.insert("exp".into(), json!({"mean":r1(m.mean),"med":r1(m.median),"sd":r1(m.sd),"p2":r1(m.p2),"blk":r1(m.black),"wht":r1(m.white),"hist":m.hist.map(r1),"v":verdict(m)}));
                    }
                    if want.sharpness {
                        o.insert("sh".into(), json!({"s":r1(rel(m.focus,max_focus)),"pk":r1(rel(m.peak,max_peak)),"raw":m.focus.round() as u64}));
                    }
                    if want.duplicates {
                        o.insert("dh".into(), json!(format!("{:016x}", m.hash)));
                    }
                    if want.color
                        && let Some(c) = &m.col
                    {
                        o.insert("col".into(), c.clone());
                    }
                    if let Some(ev) = f.ev {
                        o.insert("ev".into(), json!(r1(ev)));
                    }
                    if f.edited {
                        o.insert("ed".into(), json!(true));
                    }
                }
                Ok((m, f)) => {
                    if want.exposure && verdict(m) != "balanced" {
                        o.insert("v".into(), json!(verdict(m)));
                    }
                    if want.sharpness {
                        o.insert("s".into(), json!(rel(m.focus, max_focus).round() as u64));
                        o.insert("pk".into(), json!(rel(m.peak, max_peak).round() as u64));
                    }
                    if want.color
                        && let Some(c) = &m.col
                    {
                        o.insert("col".into(), c.clone());
                    }
                    if f.edited {
                        o.insert("ed".into(), json!(true));
                    }
                }
            }
            (name(r), Value::Object(o))
        })
        .collect::<Map<_, _>>();
    let mut key = vec!["photos: by ref"];
    if want.exposure {
        key.push(if want.detail {
            "exp: mean/med/sd (std dev)/p2 (2nd percentile) luminance 0-100, blk/wht % pixels with a channel <=4/>=250, hist 8 luminance bins %, v verdict"
        } else {
            "v: verdict if not balanced"
        });
        key.push(
            "clipped_highlights >2% px with a channel >=250, clipped_shadows >8% px <=4, dark/bright mean luminance <25/>75 of 100",
        );
    }
    if want.sharpness {
        key.push(if want.detail {
            "sh: s whole-frame focus, pk sharpest of 4x4 regions, 100 = best in this call; raw Laplacian variance"
        } else {
            "s/pk: focus of frame/sharpest region, 100 = best here"
        });
    }
    if want.color {
        key.push(COL_KEY);
    }
    if want.detail {
        key.push("dh: difference hash; ev: EV100 from EXIF; st/err: preview not ready");
    }
    if want.scenes {
        key.push("ed: already edited");
    }
    if want.duplicates {
        key.push("dups: near-duplicates (dHash <=10/64 bits), sharpest first");
    }
    if want.scenes {
        key.push("scenes: capture order, split on gap >max(60s,min(300s,8x median gap)), camera change or layout/colour distance >20; each holds edit groups (distance <=10, EV100 within 1.5 stops, else luminance within 8). rep: most typical member, n: count, m: members, o: stops to add to match rep, v: rep verdict");
    }
    let mut out = json!({
        "freshness":"unverified",
        "source":"Lightroom preview cache or SDK thumbnail, 512 px; may lag the latest edit",
        "key":key.join(". "),
        "photos":photos,
    });
    if want.duplicates {
        out["dups"] = json!(dup_groups(refs, rows));
    }
    if want.scenes {
        out["scenes"] = json!(
            scenes(rows)
                .iter()
                .map(|scene| scene
                    .iter()
                    .map(|group| group_json(refs, rows, group))
                    .collect::<Vec<_>>())
                .collect::<Vec<_>>()
        );
    }
    out
}

fn name(r: &Value) -> String {
    r.as_str().map_or_else(|| r.to_string(), str::to_owned)
}

fn group_json(refs: &[Value], rows: &[Row], group: &[usize]) -> Value {
    let rep = representative(rows, group);
    let (rm, rf) = rows[rep].as_ref().expect("ok");
    let mut g = json!({"rep":refs[rep],"n":group.len()});
    if verdict(rm) != "balanced" {
        g["v"] = json!(verdict(rm));
    }
    if group.len() > 1 {
        g["m"] = json!(group.iter().map(|&i| refs[i].clone()).collect::<Vec<_>>());
        let mut offsets = Map::new();
        for &i in group {
            if let (Some(me), Some(re)) = (rows[i].as_ref().expect("ok").1.ev, rf.ev) {
                let stops = r1(me - re);
                if stops != 0.0 {
                    offsets.insert(name(&refs[i]), json!(stops));
                }
            }
        }
        if !offsets.is_empty() {
            g["o"] = Value::Object(offsets);
        }
    }
    g
}

/// Near-duplicate groups (single linkage by Hamming distance), sharpest first.
fn dup_groups(refs: &[Value], rows: &[Row]) -> Vec<Vec<Value>> {
    let n = rows.len();
    let mut parent = (0..n).collect::<Vec<_>>();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for a in 0..n {
        let Ok(ma) = &rows[a] else { continue };
        for (b, other) in rows.iter().enumerate().skip(a + 1) {
            if let Ok(mb) = other
                && (ma.0.hash ^ mb.0.hash).count_ones() <= DUP_BITS
            {
                let (x, y) = (find(&mut parent, a), find(&mut parent, b));
                parent[x.max(y)] = x.min(y);
            }
        }
    }
    let mut sets: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, row) in rows.iter().enumerate() {
        if row.is_ok() {
            let root = find(&mut parent, i);
            sets[root].push(i);
        }
    }
    let key = |i: usize| {
        rows[i]
            .as_ref()
            .map_or((0.0, 0.0), |m| (m.0.peak, m.0.focus))
    };
    sets.into_iter()
        .filter(|s| s.len() > 1)
        .map(|mut s| {
            s.sort_by(|&a, &b| {
                key(b)
                    .partial_cmp(&key(a))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            s.into_iter().map(|i| refs[i].clone()).collect()
        })
        .collect()
}

fn measure_file(
    path: &Path,
    root: &Path,
    catalog: &Value,
    cell: &Value,
    color: bool,
) -> Result<Metrics> {
    checked_file(path, root)?;
    ensure!(
        std::fs::metadata(path)?.len() <= crate::thumbnail::MAX_INPUT,
        "Preview encoded size exceeds limit"
    );
    let bytes = std::fs::read(path)?;
    let (pixels, _) = decode_profiled(&bytes)?;
    if cell["source"] != "cache" {
        crate::thumbnail::save_async(root, catalog, cell, 512, bytes);
    }
    let mut m = measure(&pixels);
    if color {
        m.col = Some(crate::color::measure(&pixels).json());
    }
    Ok(m)
}

/// Decode a caller's reference JPEG. The path is already inside allowed roots.
fn read_reference(path: &Path) -> Result<RgbImage> {
    let shown = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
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
    decode_profiled(&bytes)
        .and_then(|(p, icc)| crate::contact_sheet::convert_profile(p, icc, true))
        .with_context(|| format!("REFERENCE_UNREADABLE: {shown} could not be decoded as JPEG"))
}

fn reference_entry(path: &Path) -> Value {
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    match read_reference(path) {
        Err(e) => json!({"file": name, "err": format!("{e:#}")}),
        Ok(image) => json!({"file": name, "col": crate::color::measure(&image).json()}),
    }
}

async fn reference_files(jobs: &Jobs, files: &[Value]) -> Result<Vec<Value>> {
    let mut tasks = Vec::with_capacity(files.len());
    for f in files {
        let raw = f.as_str().context("files must hold paths")?;
        let name = Path::new(raw)
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        tasks.push(
            match config::authorized_path(raw, &jobs.config.allowed_roots) {
                Ok(path) => Ok(tokio::task::spawn_blocking(move || reference_entry(&path))),
                Err(e) => Err(json!({"file": name, "err": format!("{e:#}")})),
            },
        );
    }
    let mut out = Vec::with_capacity(tasks.len());
    for t in tasks {
        out.push(match t {
            Ok(task) => task.await?,
            Err(v) => v,
        });
    }
    Ok(out)
}

pub async fn analyze(jobs: &Jobs, args: Value) -> Result<Value> {
    let permit = slots()
        .clone()
        .try_acquire_owned()
        .context("BUSY: a photo analysis is already running")?;
    let files = match args["files"].as_array() {
        Some(f) => {
            ensure!((1..=5).contains(&f.len()), "files must hold 1..5 paths");
            Some(reference_files(jobs, f).await?)
        }
        None => None,
    };
    let Some(refs) = args["photo_ids"].as_array().cloned() else {
        let files = files.context("photo_ids is required")?;
        return Ok(json!({"key": COL_KEY, "files": files}));
    };
    ensure!(
        (1..=200).contains(&refs.len()),
        "photo_ids must hold 1..200 references"
    );
    // Without include: the four photo measures; color only when named.
    let has = |k: &str| {
        args["include"]
            .as_array()
            .map_or(k != "color", |list| list.iter().any(|v| v == k))
    };
    let want = Want {
        exposure: has("exposure"),
        sharpness: has("sharpness"),
        duplicates: has("duplicates"),
        scenes: has("scenes"),
        color: has("color"),
        detail: args["detail"] == true,
    };
    let root = jobs.paths.root.join("artifacts/contact-sheets");
    private_dir(&root)?;
    let sheet_id = uuid::Uuid::new_v4().to_string();
    let sheet = root.join(&sheet_id);
    private_dir(&sheet)?;
    // Fetch chunk by chunk through the shared cache-first route; decode each
    // chunk on a blocking worker while the next chunk is being fetched.
    let mut pending = Vec::new();
    for chunk in refs.chunks(CHUNK) {
        let request_id = uuid::Uuid::new_v4().to_string();
        let folder = sheet.join(&request_id);
        private_dir(&folder)?;
        let artifacts = PageArtifacts {
            folder: folder.clone(),
            paths: jobs.paths.clone(),
            operation: request_id.clone(),
        };
        let mut input = json!({"catalog_id":args["catalog_id"],"sheet_id":sheet_id,"request_id":request_id,"photo_refs":chunk,"preview_mode":"auto"});
        if want.scenes {
            input["facts"] = json!(true);
        }
        let fetched =
            crate::preview_cache::race_call_id(jobs, &request_id, "_sheet_thumbnails", input, 90)
                .await;
        let state = jobs.paths.root.clone();
        let catalog = args["catalog_id"].clone();
        let inputs = chunk.to_vec();
        pending.push(tokio::task::spawn_blocking(move || -> Vec<(Value, Row)> {
            let _artifacts = artifacts;
            let manifest = match fetched {
                Ok(m) => m,
                Err(e) => {
                    return inputs
                        .into_iter()
                        .map(|r| (r, Err(e.to_string())))
                        .collect();
                }
            };
            inputs
                .into_iter()
                .enumerate()
                .map(|(i, input)| {
                    let cell = &manifest["cells"][i];
                    // Report the canonical reference, whatever form was passed in.
                    let reference = if cell["photo_ref"].is_string() {
                        cell["photo_ref"].clone()
                    } else {
                        input
                    };
                    if cell["status"] != "ok" {
                        return (
                            reference,
                            Err(cell["error"]
                                .as_str()
                                .unwrap_or("preview not ready")
                                .to_owned()),
                        );
                    }
                    let row = measure_file(
                        &folder.join(format!("{}.jpg", i + 1)),
                        &state,
                        &catalog,
                        cell,
                        want.color,
                    )
                    .map(|m| (m, Facts::from_cell(&cell["facts"])))
                    .map_err(|e| e.to_string());
                    (reference, row)
                })
                .collect()
        }));
    }
    let mut refs = Vec::with_capacity(refs.len());
    let mut rows = Vec::with_capacity(refs.capacity());
    for task in pending {
        for (reference, row) in task.await? {
            refs.push(reference);
            rows.push(row);
        }
    }
    let _ = std::fs::remove_dir(&sheet);
    drop(permit);
    let mut out = tokio::task::spawn_blocking(move || report(&refs, &rows, want)).await?;
    if let Some(files) = files {
        if !want.color {
            out["key"] = json!(format!(
                "{}. {COL_KEY}",
                out["key"].as_str().unwrap_or_default()
            ));
        }
        out["files"] = json!(files);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgb, imageops};

    const ALL: Want = Want {
        exposure: true,
        sharpness: true,
        duplicates: true,
        scenes: true,
        color: false,
        detail: false,
    };

    fn synthetic(w: u32, h: u32, f: impl Fn(u32, u32) -> u8) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            let v = f(x, y);
            Rgb([v, v, v])
        })
    }
    /// A smooth scene (gradient and a dark block) with fine texture on top.
    fn checker(x: u32, y: u32) -> u8 {
        let base = (x / 4 + y / 4) as i32
            + if (200..400).contains(&x) && y < 250 {
                -60
            } else {
                60
            };
        let texture = if (x / 3 + y / 3).is_multiple_of(2) {
            -30
        } else {
            30
        };
        (base + texture).clamp(0, 255) as u8
    }
    /// A coloured scene: `layout` picks where a bright block sits, `tint` the light colour.
    fn scene(layout: u32, tint: [i32; 3], gain: f64) -> RgbImage {
        RgbImage::from_fn(300, 200, |x, y| {
            let block = (x / 100 + y / 100 * 3) == layout;
            let base = 40 + (x / 10) as i32 + if block { 50 } else { 0 };
            Rgb([0, 1, 2].map(|c| ((f64::from(base + tint[c])) * gain).clamp(0.0, 255.0) as u8))
        })
    }
    fn facts(t: Option<f64>, shutter: f64) -> Facts {
        Facts::from_cell(&json!({"t":t,"iso":100,"ss":shutter,"f":4.0,"cam":"Z 6"}))
    }
    fn refs(n: usize) -> Vec<Value> {
        (0..n).map(|i| json!(format!("{}", i + 1))).collect()
    }
    fn flat(scenes: &[Vec<Vec<usize>>]) -> Vec<Vec<usize>> {
        scenes.iter().map(|s| s.concat()).collect()
    }

    #[test]
    fn spread_and_low_percentile() {
        let flat = measure(&synthetic(300, 200, |_, _| 128));
        assert!(flat.sd < 0.5 && (flat.p2 - flat.mean).abs() < 0.5);
        let ramp = measure(&synthetic(256, 100, |x, _| x as u8));
        assert!((ramp.sd - 29.0).abs() < 0.5, "{}", ramp.sd);
        assert!((ramp.p2 - 2.0).abs() < 0.5, "{}", ramp.p2);
    }

    #[test]
    fn exposure_verdicts_and_histogram() {
        let dark = measure(&synthetic(300, 200, |_, _| 30));
        assert_eq!(verdict(&dark), "dark");
        assert!((dark.hist[0] - 100.0).abs() < 1e-9);
        let white = measure(&synthetic(300, 200, |x, _| if x < 30 { 255 } else { 128 }));
        assert_eq!(verdict(&white), "clipped_highlights");
        assert!((white.white - 10.0).abs() < 0.5);
        let mid = measure(&synthetic(300, 200, |x, _| (x * 255 / 299) as u8));
        assert_eq!(verdict(&mid), "balanced");
        assert!((mid.median - 50.0).abs() < 2.0);
    }

    #[test]
    fn sharpness_and_duplicates() {
        let sharp = synthetic(600, 400, checker);
        let blurred = imageops::blur(&sharp, 3.0);
        // Sharp only in one corner: peak stays high while the frame average drops.
        let corner = RgbImage::from_fn(600, 400, |x, y| {
            if x < 150 && y < 100 {
                *sharp.get_pixel(x, y)
            } else {
                *blurred.get_pixel(x, y)
            }
        });
        let other = synthetic(600, 400, |x, _| (255 - x * 255 / 599) as u8);
        let all = [&sharp, &blurred, &corner, &other].map(measure);
        assert!(all[0].focus > all[1].focus * 5.0);
        assert!(all[2].peak > all[2].focus * 4.0);
        let ids = ["a", "b", "c", "d"].map(|s| json!(s)).to_vec();
        let rows = all
            .iter()
            .cloned()
            .map(|m| Ok((m, Facts::default())))
            .collect::<Vec<Row>>();
        let detail = Want {
            detail: true,
            ..ALL
        };
        let out = report(&ids, &rows, detail);
        assert_eq!(out["photos"]["a"]["sh"]["s"], 100.0);
        assert_eq!(out["freshness"], "unverified");
        let dups = out["dups"].as_array().unwrap();
        assert!(
            dups.iter()
                .any(|g| g[0] == "a" && g.as_array().unwrap().contains(&json!("b")))
        );
        assert!(
            !dups
                .iter()
                .flat_map(|g| g.as_array().unwrap())
                .any(|r| r == "d")
        );
        let only = Want {
            exposure: false,
            sharpness: false,
            scenes: false,
            ..detail
        };
        let partial = report(
            &ids[..2],
            &[rows[0].clone(), Err("not cached".into())],
            only,
        );
        assert_eq!(partial["photos"]["b"]["st"], "not_ready");
        assert!(partial["photos"]["a"].get("exp").is_none());
        // Default rows are lean: integers, no hash, no histogram.
        let lean = report(&ids, &rows, ALL);
        assert_eq!(
            lean["photos"]["b"],
            json!({"s":0,"pk":0,"v":"clipped_highlights"})
        );
        assert!(!lean["key"].as_str().unwrap().contains("hist"));
    }

    #[test]
    fn scenes_by_time_colour_and_brackets() {
        let warm = [40, 0, -30];
        let cool = [-30, 0, 40];
        let green = [-20, 40, -20];
        // Scene 1: three warm frames; scene 2 after a long gap; scene 3 is close in
        // time but in different light. Photo 4 is a one-stop bracket of photo 3.
        let photos = [
            (scene(0, warm, 1.0), Some(0.0), 0.01),
            (scene(0, warm, 1.0), Some(5.0), 0.01),
            (scene(0, warm, 1.0), Some(9.0), 0.01),
            (scene(0, warm, 0.5), Some(10.0), 0.005),
            (scene(4, cool, 1.0), Some(4000.0), 0.01),
            (scene(4, cool, 1.0), Some(4004.0), 0.01),
            (scene(8, green, 1.0), Some(4010.0), 0.01),
        ];
        let rows = photos
            .iter()
            .map(|(img, t, s)| Ok((measure(img), facts(*t, *s))))
            .collect::<Vec<Row>>();
        assert_eq!(
            flat(&scenes(&rows)),
            vec![vec![0, 1, 2, 3], vec![4, 5], vec![6]]
        );
        let out = report(&refs(7), &rows, ALL);
        let first = &out["scenes"][0][0];
        assert_eq!(first["n"], 4);
        let offsets = first["o"].as_object().unwrap();
        assert_eq!(offsets.len(), 1);
        assert_eq!(offsets["4"], 1.0);

        // Missing capture times: input order, colour still splits scenes.
        let mut untimed = rows.clone();
        for row in &mut untimed {
            row.as_mut().unwrap().1.time = None;
        }
        untimed.swap(0, 6);
        assert_eq!(flat(&scenes(&untimed)).len(), 4);

        // One photo; a not-ready photo is left out of every group.
        let single = vec![rows[0].clone(), Err("missing".into())];
        let out = report(&refs(2), &single, ALL);
        assert_eq!(out["scenes"], json!([[{"rep":"1","n":1}]]));
        println!(
            "{}",
            serde_json::to_string(&report(&refs(7), &rows, ALL)).unwrap()
        );
    }

    #[test]
    fn two_hundred_photos_stay_small_and_fast() {
        let tints = [[40, 0, -30], [-30, 0, 40], [-20, 40, -20], [0, 0, 0]];
        let images = (0..8)
            .map(|k| measure(&scene(k % 9, tints[k as usize % 4], 1.0)))
            .collect::<Vec<_>>();
        let rows = (0..200)
            .map(|i| {
                let k = i / 25;
                let f = Facts::from_cell(&json!({"t":(k * 3600 + i * 7) as f64,"iso":100,"ss":if i % 5 == 0 {0.005} else {0.01},"f":4.0,"cam":"Z 6","ed":i % 3 == 0}));
                // Real frames differ: only every fifth photo repeats its neighbour.
                let mut m = images[k].clone();
                if i % 5 != 0 {
                    m.hash = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                }
                Ok((m, f))
            })
            .collect::<Vec<Row>>();
        let ids = (0..200)
            .map(|i| json!(format!("{}", 100_000 + i)))
            .collect::<Vec<_>>();
        let start = std::time::Instant::now();
        let out = report(&ids, &rows, ALL);
        let cost = start.elapsed();
        let bytes = serde_json::to_vec(&out).unwrap().len();
        println!(
            "200 photos: grouping+report {cost:?}, default result {bytes} bytes, {} scenes",
            out["scenes"].as_array().unwrap().len()
        );
        assert_eq!(out["scenes"].as_array().unwrap().len(), 8);
        assert!(bytes < 13_000);
    }

    #[test]
    fn per_photo_cost() {
        // A typical 1024-pixel cache preview, encoded and decoded like a real one.
        let src = synthetic(1024, 683, |x, y| ((x * 7 + y * 3) % 251) as u8);
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
            .encode_image(&src)
            .unwrap();
        let runs = 40;
        let start = std::time::Instant::now();
        for _ in 0..runs {
            std::hint::black_box(measure(&src));
        }
        let maths = start.elapsed() / runs;
        let small = imageops::thumbnail(&src, 512, 342);
        let start = std::time::Instant::now();
        for _ in 0..runs {
            std::hint::black_box(measure(&small));
        }
        println!("maths at 512 without resize {:?}", start.elapsed() / runs);
        let start = std::time::Instant::now();
        for _ in 0..runs {
            let (pixels, _) = decode_profiled(&jpeg).unwrap();
            std::hint::black_box(measure(&pixels));
        }
        let total = start.elapsed() / runs;
        println!("analysis per photo: maths {maths:?}, decode+maths {total:?} (1024x683 preview)");
        // Unoptimised builds on shared CI runners are several times slower.
        if !cfg!(debug_assertions) {
            assert!(total.as_millis() < 250);
        }
    }

    #[test]
    fn color_only_when_asked() {
        let mut m = measure(&scene(0, [0, 0, 0], 1.0));
        m.col = Some(crate::color::measure(&scene(0, [0, 0, 0], 1.0)).json());
        let rows: Vec<Row> = vec![Ok((m, facts(None, 0.01)))];
        let ids = refs(1);
        let plain = report(&ids, &rows, ALL);
        assert!(!plain.to_string().contains("\"col\""));
        for detail in [false, true] {
            let out = report(
                &ids,
                &rows,
                Want {
                    color: true,
                    detail,
                    ..ALL
                },
            );
            let row = &out["photos"][name(&ids[0])];
            assert_eq!(row["col"]["t"].as_array().unwrap().len(), 7, "{out}");
            assert!(out["key"].as_str().unwrap().contains("curve units (0-255)"));
        }
    }

    #[test]
    fn reference_files_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("ref.jpg");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n0000").unwrap();
        let e = reference_entry(&png);
        assert_eq!(e["file"], "ref.jpg");
        assert!(
            e["err"]
                .as_str()
                .unwrap()
                .starts_with("REFERENCE_NOT_JPEG: ref.jpg"),
            "{e}"
        );
        let broken = dir.path().join("broken.jpg");
        std::fs::write(&broken, [0xFF, 0xD8, 0xFF, 0xE0, 0, 1, 2]).unwrap();
        assert!(
            read_reference(&broken)
                .unwrap_err()
                .to_string()
                .starts_with("REFERENCE_UNREADABLE")
        );
        let good = dir.path().join("good.jpg");
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(&scene(0, [10, 0, -10], 1.0))
            .unwrap();
        std::fs::write(&good, &jpeg).unwrap();
        let e = reference_entry(&good);
        assert_eq!(e["file"], "good.jpg");
        assert!(e["col"]["h"].is_array(), "{e}");
        assert_eq!(e, json!({"file":"good.jpg", "col":e["col"]}));

        // The same pixels must give the same response even with an edit recipe attached.
        let xmp = b"http://ns.adobe.com/xap/1.0/\0<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'><rdf:Description xmlns:crs='http://ns.adobe.com/camera-raw-settings/1.0/' crs:Exposure2012='+3.0'/></rdf:RDF>";
        let mut segment = vec![0xff, 0xe1];
        segment.extend_from_slice(&((xmp.len() + 2) as u16).to_be_bytes());
        segment.extend_from_slice(xmp);
        jpeg.splice(2..2, segment);
        std::fs::write(&good, jpeg).unwrap();
        assert_eq!(reference_entry(&good), e);
        let elsewhere = dir.path().join("inside");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let err = config::authorized_path(good.to_str().unwrap(), &[elsewhere]).unwrap_err();
        assert!(err.to_string().contains("outside allowed_roots"), "{err}");
    }

    /// Real-file check: LIGHTROOM_MCP_REFERENCE=/path/a.jpg[:/path/b.jpg] cargo test -- --ignored print_reference
    #[test]
    #[ignore]
    fn print_reference() {
        let paths = std::env::var("LIGHTROOM_MCP_REFERENCE").unwrap();
        for p in paths.split(':') {
            println!("{}", reference_entry(Path::new(p)));
        }
    }
}
