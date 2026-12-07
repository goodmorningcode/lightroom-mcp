//! Colour readout of one image: sRGB luma percentiles (0-255, point-curve
//! units) and, in Oklab x100, mean chroma, the cast of near-neutral pixels by tone zone and
//! the chromatic pixels by hue group. Pure statistics on a 256 px working image.
use image::RgbImage;
use serde_json::{Value, json};
use std::sync::OnceLock;

/// Long edge of the working image.
const EDGE: u32 = 256;
/// Below this chroma (x100) a pixel counts as near-neutral.
const NEUTRAL_C: f64 = 5.0;
/// Neutral tone zones: dark below 35, mid below 70, light from 70.
const ZONES: [f64; 2] = [35.0, 70.0];
/// Upper hue edges in degrees: red/pink 345-40, orange, yellow, green, cyan, blue, purple.
const HUE_EDGES: [f64; 7] = [40.0, 85.0, 125.0, 175.0, 230.0, 290.0, 345.0];
/// A group holding less than this share (%) is reported as 0.
const MIN_SHARE: f64 = 1.0;
const PERCENTILES: [f64; 7] = [1.0, 5.0, 25.0, 50.0, 75.0, 95.0, 99.0];
/// Pixels with a channel at or above WHITE, or all channels at or below BLACK,
/// carry no colour information.
const WHITE: u8 = 250;
const BLACK: u8 = 4;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Group {
    /// Percent of all pixels.
    pub share: f64,
    pub l: f64,
    pub a: f64,
    pub b: f64,
    pub chroma: f64,
}

impl Group {
    fn hue(&self) -> f64 {
        self.b.atan2(self.a).to_degrees().rem_euclid(360.0)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Color {
    pub t: [f64; 7],
    pub c: f64,
    pub n: [Group; 3],
    pub h: [Group; 7],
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

fn hue_group(a: f64, b: f64) -> usize {
    let h = b.atan2(a).to_degrees().rem_euclid(360.0);
    match HUE_EDGES.iter().position(|&e| h < e) {
        Some(0) | None => 0,
        Some(i) => i,
    }
}

/// Measure one decoded sRGB image.
pub(crate) fn measure(img: &RgbImage) -> Color {
    let (w0, h0) = img.dimensions();
    let small;
    let img = if w0.max(h0) > EDGE {
        let scale = f64::from(EDGE) / f64::from(w0.max(h0));
        let w = ((f64::from(w0) * scale).round() as u32).max(1);
        let h = ((f64::from(h0) * scale).round() as u32).max(1);
        small = crate::analysis::shrink(img, w, h);
        &small
    } else {
        img
    };
    let lut = srgb_lut();
    let total = img.pixels().len();
    let mut lightness = Vec::with_capacity(total);
    let mut chroma_sum = 0.0;
    // Sums per group: count, L, a, b, chroma.
    let mut n = [[0f64; 5]; 3];
    let mut h = [[0f64; 5]; 7];
    for p in img.pixels() {
        let [l, a, b] =
            oklab(lut[p[0] as usize], lut[p[1] as usize], lut[p[2] as usize]).map(|v| v * 100.0);
        let c = a.hypot(b);
        lightness
            .push(0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]));
        chroma_sum += c;
        if p.0.iter().any(|&v| v >= WHITE) || p.0.iter().all(|&v| v <= BLACK) {
            continue;
        }
        let slot = if c < NEUTRAL_C {
            &mut n[ZONES.iter().position(|&z| l < z).unwrap_or(2)]
        } else {
            &mut h[hue_group(a, b)]
        };
        for (s, v) in slot.iter_mut().zip([1.0, l, a, b, c]) {
            *s += v;
        }
    }
    lightness.sort_by(f64::total_cmp);
    let count = total.max(1) as f64;
    let group = |s: &[f64; 5]| {
        let k = s[0].max(1.0);
        Group {
            share: s[0] * 100.0 / count,
            l: s[1] / k,
            a: s[2] / k,
            b: s[3] / k,
            chroma: s[4] / k,
        }
    };
    Color {
        t: PERCENTILES.map(|p| {
            let last = lightness.len().saturating_sub(1);
            lightness
                .get((p / 100.0 * last as f64).round() as usize)
                .copied()
                .unwrap_or(0.0)
        }),
        c: chroma_sum / count,
        n: n.each_ref().map(group),
        h: h.each_ref().map(group),
    }
}

/// A number rounded to `places` decimals; integral values become JSON integers.
fn compact(v: f64, places: i32) -> Value {
    let k = 10f64.powi(places);
    let r = (v * k).round() / k;
    if r.fract() == 0.0 && r.abs() < 9e15 {
        json!(r as i64)
    } else {
        json!(r)
    }
}
fn r1(v: f64) -> Value {
    compact(v, 1)
}

impl Color {
    /// Compact form: groups under 1% of the frame are the bare number 0.
    pub(crate) fn json(&self) -> Value {
        let small = |g: &Group| g.share < MIN_SHARE;
        json!({
            "t": self.t.map(|v| compact(v, 0)),
            "c": r1(self.c),
            "n": self.n.iter().map(|g| if small(g) { json!(0) } else {
                json!([r1(g.share), r1(g.a), r1(g.b)])
            }).collect::<Vec<_>>(),
            "h": self.h.iter().map(|g| if small(g) { json!(0) } else {
                json!([r1(g.share), r1(g.l), r1(g.chroma), compact(g.hue(), 0)])
            }).collect::<Vec<_>>(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    #[test]
    fn grey_ramp_percentiles() {
        let img = RgbImage::from_fn(256, 4, |x, _| Rgb([x as u8; 3]));
        let c = measure(&img);
        // 1024 sorted values, four of each grey level; nearest rank.
        for (i, p) in PERCENTILES.iter().enumerate() {
            let rank = (p / 100.0 * 1023.0).round() as usize;
            assert!((c.t[i] - (rank / 4) as f64).abs() < 1e-6, "p{p}");
        }
        assert_eq!(
            measure(&img).json()["t"],
            json!([2, 12, 64, 128, 191, 243, 253])
        );
        assert!(c.c < 0.5);
        // Clipped ends stay in t but leave the neutral zones.
        let neutral: f64 = c.n.iter().map(|g| g.share).sum();
        assert!(neutral < 100.0 && neutral > 95.0);
        assert!(c.h.iter().all(|g| g.share == 0.0));
    }

    #[test]
    fn patches_land_in_their_hue_group() {
        // One saturated, unclipped patch per group, in group order.
        let patches: [[u8; 3]; 7] = [
            [200, 40, 90],  // red/pink
            [220, 120, 30], // orange
            [200, 190, 40], // yellow
            [50, 170, 60],  // green
            [40, 180, 190], // cyan
            [40, 80, 210],  // blue
            [140, 50, 200], // purple
        ];
        let img = RgbImage::from_fn(70, 10, |x, _| Rgb(patches[(x / 10) as usize]));
        let c = measure(&img);
        let v = c.json();
        for (i, rgb) in patches.iter().enumerate() {
            let lut = srgb_lut();
            let [l, a, b] = oklab(
                lut[rgb[0] as usize],
                lut[rgb[1] as usize],
                lut[rgb[2] as usize],
            )
            .map(|v| v * 100.0);
            let g = c.h[i];
            assert!((g.share - 100.0 / 7.0).abs() < 1e-9, "group {i}: {g:?}");
            assert!((g.l - l).abs() < 1e-6);
            let hue = b.atan2(a).to_degrees().rem_euclid(360.0);
            assert_eq!(v["h"][i][3], json!(hue.round() as i64), "group {i}");
        }
        assert!(c.n.iter().all(|g| g.share == 0.0));
    }

    #[test]
    fn warm_cast_shows_in_every_neutral_zone() {
        let img = RgbImage::from_fn(90, 10, |x, _| {
            let v = [40u8, 120, 210][(x / 30) as usize];
            Rgb([v.saturating_add(4), v, v.saturating_sub(5)])
        });
        let c = measure(&img);
        for g in c.n {
            assert!(g.share > 30.0 && g.b > 0.0, "{g:?}");
        }
        let v = c.json();
        for z in 0..3 {
            assert!(v["n"][z][2].as_f64().unwrap() > 0.0, "{v}");
        }
    }

    #[test]
    fn small_groups_serialise_as_zero() {
        // 1 green pixel in 200 = 0.5% of the frame.
        let img = RgbImage::from_fn(200, 1, |x, _| {
            if x == 0 {
                Rgb([50, 170, 60])
            } else {
                Rgb([128, 128, 128])
            }
        });
        let v = measure(&img).json();
        assert_eq!(v["h"][3], json!(0));
        assert_eq!(v["n"][0], json!(0));
        assert!(v["n"][1].is_array());
        assert_eq!(v["h"].as_array().unwrap().len(), 7);
    }

    #[test]
    fn large_images_are_shrunk() {
        let img = RgbImage::from_pixel(1024, 512, Rgb([200, 100, 50]));
        let c = measure(&img);
        assert!((c.h[1].share - 100.0).abs() < 1e-9);
    }
}
