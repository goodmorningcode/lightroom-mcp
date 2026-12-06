//! Plain-text report for `lightroom-mcp bench-previews`.
use serde_json::Value;
use std::fmt::Write;

pub fn median(values: &mut [f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    Some(if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    })
}

#[derive(Debug, Default, PartialEq)]
pub struct EdgeSummary {
    pub edge: u64,
    pub sdk_median_ms: Option<f64>,
    pub sdk_worst_ms: Option<f64>,
    pub sdk_images: usize,
    pub sdk_failures: usize,
    pub sdk_oversized: usize,
    pub cache_median_ms: Option<f64>,
    pub cache_worst_ms: Option<f64>,
    pub cache_hits: usize,
    pub cache_misses: usize,
}

fn rows<'a>(result: &'a Value, key: &str) -> Vec<&'a Value> {
    result["photos"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| match key {
            "sdk" => p["sdk"].as_array(),
            _ => p["cache"]["reads"].as_array(),
        })
        .flatten()
        .collect()
}

/// SDK timings are milliseconds to the first callback, whether or not it had
/// an image; requests that never called back count as failures only.
pub fn summarize(result: &Value, edges: &[u64]) -> Vec<EdgeSummary> {
    let sdk = rows(result, "sdk");
    let cache = rows(result, "cache");
    edges
        .iter()
        .map(|&edge| {
            let mine = |r: &&&Value| r["requested_edge"].as_u64() == Some(edge);
            let mut s = EdgeSummary {
                edge,
                ..Default::default()
            };
            let mut sdk_ms = Vec::new();
            for r in sdk.iter().filter(mine) {
                if let Some(ms) = r["first_callback_ms"].as_f64() {
                    sdk_ms.push(ms);
                }
                match (r["width"].as_u64(), r["height"].as_u64()) {
                    (Some(w), Some(h)) => {
                        s.sdk_images += 1;
                        if w.max(h) > 2 * edge {
                            s.sdk_oversized += 1;
                        }
                    }
                    _ => s.sdk_failures += 1,
                }
            }
            s.sdk_worst_ms = sdk_ms.iter().copied().reduce(f64::max);
            s.sdk_median_ms = median(&mut sdk_ms);
            let mut cache_ms = Vec::new();
            for r in cache.iter().filter(mine) {
                if r["hit"] == true {
                    s.cache_hits += 1;
                    cache_ms.extend(r["ms"].as_f64());
                } else {
                    s.cache_misses += 1;
                }
            }
            s.cache_worst_ms = cache_ms.iter().copied().reduce(f64::max);
            s.cache_median_ms = median(&mut cache_ms);
            s
        })
        .collect()
}

/// Largest JPEG the SDK returned: (bytes, width, height, requested edge).
pub fn largest(result: &Value) -> Option<(u64, u64, u64, u64)> {
    rows(result, "sdk")
        .iter()
        .flat_map(|r| {
            r["callbacks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(move |c| (r, c))
        })
        .filter_map(|(r, c)| {
            Some((
                c["bytes"].as_u64()?,
                c["width"].as_u64()?,
                c["height"].as_u64()?,
                r["requested_edge"].as_u64()?,
            ))
        })
        .max()
}

fn ms(v: Option<f64>) -> String {
    v.map_or("-".into(), |v| format!("{v:.0}"))
}
fn text(v: &Value) -> String {
    match v {
        Value::Null => "-".into(),
        Value::String(s) => s.clone(),
        v => v.to_string(),
    }
}

pub fn report(result: &Value, edges: &[u64]) -> String {
    let mut out = String::new();
    let photos = result["photos"].as_array().map_or(&[][..], Vec::as_slice);
    let _ = writeln!(
        out,
        "{} of {} selected photo(s) measured",
        photos.len(),
        text(&result["selected"])
    );
    for p in photos {
        let _ = writeln!(
            out,
            "\n{}  {}  {}x{}  adjusted={}  last_edit={}",
            text(&p["photo_ref"]),
            text(&p["file_format"]),
            text(&p["width"]),
            text(&p["height"]),
            text(&p["has_adjustments"]),
            text(&p["last_edit_time"])
        );
        let _ = writeln!(
            out,
            "  {:>5} {:>7} {:>5} {:>11} {:>9}  {:>8} {:>11}  note",
            "edge", "sdk_ms", "calls", "sdk_size", "sdk_kb", "cache_ms", "cache_level"
        );
        let reads = p["cache"]["reads"].as_array();
        for (i, s) in p["sdk"].as_array().into_iter().flatten().enumerate() {
            let c = reads.and_then(|r| r.get(i)).unwrap_or(&Value::Null);
            let size = match (s["width"].as_u64(), s["height"].as_u64()) {
                (Some(w), Some(h)) => format!("{w}x{h}"),
                _ => "-".into(),
            };
            let level = if c["hit"] == true {
                format!("{}x{}", text(&c["level_width"]), text(&c["level_height"]))
            } else {
                "miss".into()
            };
            let note = [&s["error"], &c["error"]]
                .iter()
                .filter_map(|e| e.as_str())
                .collect::<Vec<_>>()
                .join("; ");
            let _ = writeln!(
                out,
                "  {:>5} {:>7} {:>5} {:>11} {:>9}  {:>8} {:>11}  {}",
                text(&s["requested_edge"]),
                ms(s["first_callback_ms"].as_f64()),
                text(&s["callback_count"]),
                size,
                s["bytes"]
                    .as_u64()
                    .map_or("-".into(), |b| (b / 1024).to_string()),
                ms(c["ms"].as_f64()),
                level,
                note
            );
        }
    }
    let _ = writeln!(
        out,
        "\nSummary (ms; SDK = first callback, cache = index lookup + read + decode + resize)"
    );
    let _ = writeln!(
        out,
        "  {:>5} {:>10} {:>9} {:>9} {:>12} {:>9}",
        "edge", "sdk_median", "sdk_worst", "sdk_fail", "sdk_over_2x", "cache_med"
    );
    for s in summarize(result, edges) {
        let _ = writeln!(
            out,
            "  {:>5} {:>10} {:>9} {:>9} {:>12} {:>9}  cache_worst={} hits={}/{}",
            s.edge,
            ms(s.sdk_median_ms),
            ms(s.sdk_worst_ms),
            s.sdk_failures,
            format!("{}/{}", s.sdk_oversized, s.sdk_images),
            ms(s.cache_median_ms),
            ms(s.cache_worst_ms),
            s.cache_hits,
            s.cache_hits + s.cache_misses
        );
    }
    match largest(result) {
        Some((bytes, w, h, edge)) => {
            let _ = writeln!(
                out,
                "  Largest SDK JPEG: {w}x{h}, {} KB (requested {edge})",
                bytes / 1024
            );
        }
        None => {
            let _ = writeln!(out, "  The SDK returned no images");
        }
    }
    out
}

fn secs(ms: f64) -> String {
    format!("{:.1} s", ms / 1000.0)
}

/// One-line verdict from the fresh-cache times of phase A (no request) and B.
pub fn conclusion(a: &Value, b: &Value) -> String {
    let fresh = |p: &Value| p["cache"]["fresh"]["ms"].as_f64();
    let image = b["callbacks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|c| c["width"].is_u64())
        .and_then(|c| c["ms"].as_f64());
    let with = match (fresh(b), image) {
        (Some(ms), _) => format!("fresh cache preview after {} with a request", secs(ms)),
        (None, Some(ms)) => format!(
            "SDK image after {} with a request but no fresh cache level",
            secs(ms)
        ),
        (None, None) => "no fresh preview within 30 s even with a request".into(),
    };
    let without = match fresh(a) {
        Some(ms) => format!("after {} without", secs(ms)),
        None => "never within 10 s without".into(),
    };
    format!("{with}, {without}")
}

pub fn after_edit_report(all: &Value) -> String {
    let mut out = String::new();
    let p = &all["photo"];
    let mp = match (p["width"].as_f64(), p["height"].as_f64()) {
        (Some(w), Some(h)) => format!("{:.1} MP", w * h / 1e6),
        _ => "? MP".into(),
    };
    let size = p["file_size"]
        .as_f64()
        .map_or("?".into(), |b| format!("{:.1} MB", b / 1e6));
    let _ = writeln!(
        out,
        "{}  {}  {}  {}",
        text(&p["photo_ref"]),
        text(&p["file_format"]),
        mp,
        size
    );
    for (label, phase) in [
        ("A (no request)", &all["phase_a"]),
        ("B (one 512 px request)", &all["phase_b"]),
    ] {
        let fresh = &phase["cache"]["fresh"];
        let cache = match fresh["ms"].as_f64() {
            Some(ms) => format!(
                "fresh cache level {}x{} after {ms:.0} ms",
                text(&fresh["width"]),
                text(&fresh["height"])
            ),
            None => format!(
                "no fresh cache level within {} s",
                text(&phase["cache"]["wait_seconds"])
            ),
        };
        let _ = writeln!(out, "Phase {label}: {cache}");
        if let Some(e) = phase["cache"]["index_error"].as_str() {
            let _ = writeln!(out, "  cache index unavailable: {e}");
        }
        for c in phase["callbacks"].as_array().into_iter().flatten() {
            let _ = writeln!(
                out,
                "  callback at {} ms: {}x{} {} bytes{}",
                text(&c["ms"]),
                text(&c["width"]),
                text(&c["height"]),
                text(&c["bytes"]),
                c["error"]
                    .as_str()
                    .map_or(String::new(), |e| format!(" error={e}"))
            );
        }
        if phase["restored"] != true {
            let _ = writeln!(
                out,
                "  WARNING: Exposure2012 was NOT restored: {}",
                text(&phase["restore_error"])
            );
        }
    }
    let _ = writeln!(
        out,
        "Conclusion: {}",
        conclusion(&all["phase_a"], &all["phase_b"])
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample() -> Value {
        json!({"selected":3,"photos":[
            {"photo_ref":"c:1","sdk":[
                {"requested_edge":256,"first_callback_ms":100,"callback_count":2,"width":6000,"height":4000,"bytes":900000,
                 "callbacks":[{"ms":100,"width":6000,"height":4000,"bytes":900000},{"ms":400,"width":256,"height":171,"bytes":9000}]},
                {"requested_edge":512,"first_callback_ms":40,"callback_count":1,"width":512,"height":341,"bytes":30000,
                 "callbacks":[{"ms":40,"width":512,"height":341,"bytes":30000}]}],
             "cache":{"reads":[{"requested_edge":256,"hit":true,"ms":5.0,"level_width":640,"level_height":427},
                               {"requested_edge":512,"hit":false,"ms":1.0,"error":"no level"}]}},
            {"photo_ref":"c:2","sdk":[
                {"requested_edge":256,"first_callback_ms":300,"callback_count":1,"error":"error loading thumb","callbacks":[{"ms":300,"error":"error loading thumb"}]},
                {"requested_edge":512,"first_callback_ms":null,"callback_count":0,"error":"no callback within 15 seconds","callbacks":[]}],
             "cache":{"reads":[{"requested_edge":256,"hit":true,"ms":9.0},{"requested_edge":512,"hit":true,"ms":20.0}]}},
            {"photo_ref":"c:3","sdk":[
                {"requested_edge":256,"first_callback_ms":200,"callback_count":1,"width":256,"height":200,"bytes":8000,"callbacks":[{"ms":200,"width":256,"height":200,"bytes":8000}]}],
             "cache":{"reads":[{"requested_edge":256,"hit":true,"ms":7.0}]}}
        ]})
    }

    #[test]
    fn benchmark_is_not_a_tool() {
        for name in [
            "_benchmark_previews",
            "bench_previews",
            "benchmark_previews",
        ] {
            assert!(lightroom_mcp::contracts::validate(name, &json!({})).is_err());
            assert!(
                lightroom_mcp::contracts::tools()
                    .iter()
                    .all(|t| t.name != name)
            );
        }
        let tools = include_str!("../plugin/LightroomMCP.lrplugin/tools.json");
        assert!(!tools.contains("bench"));
    }

    #[test]
    fn after_edit_conclusion_and_report() {
        let a = json!({"restored":true,"cache":{"wait_seconds":10,"fresh":null}});
        let b = json!({"restored":true,"callbacks":[{"ms":2100,"width":512,"height":341,"bytes":40000}],
            "cache":{"wait_seconds":30,"fresh":{"ms":3400.0,"width":1024,"height":683}}});
        assert_eq!(
            conclusion(&a, &b),
            "fresh cache preview after 3.4 s with a request, never within 10 s without"
        );
        let b2 = json!({"callbacks":[{"ms":900,"width":512}],"cache":{"fresh":null}});
        assert!(conclusion(&a, &b2).starts_with("SDK image after 0.9 s"));
        let all = json!({"photo":{"photo_ref":"c:1","file_format":"RAW","width":6000,"height":4000,"file_size":90000000},
            "phase_a":a,"phase_b":{"restored":false,"restore_error":"readback 0.01","cache":{"wait_seconds":30,"fresh":null}}});
        let text = after_edit_report(&all);
        assert!(text.contains("24.0 MP  90.0 MB"));
        assert!(text.contains("NOT restored"));
    }

    #[test]
    fn fresh_level_uses_edit_time_and_window() {
        let base = 978307200.0;
        let result = json!({"write_returned":100.0,"last_edit_after":99.5});
        let changes = vec![
            json!({"unix":base+99.0,"levels":[{"edge":512,"modified":base+50.0}]}),
            json!({"unix":base+101.5,"levels":[{"edge":512,"width":512,"height":341,"modified":base+101.0}]}),
        ];
        let fresh = lightroom_mcp::preview_cache::fresh_level(&result, &changes, 10.0);
        assert_eq!(fresh["ms"], 1500.0);
        assert_eq!(fresh["width"], 512);
        assert!(lightroom_mcp::preview_cache::fresh_level(&result, &changes, 1.0).is_null());
        assert!(lightroom_mcp::preview_cache::fresh_level(&result, &changes[..1], 10.0).is_null());
    }

    #[test]
    fn median_handles_odd_even_and_empty() {
        assert_eq!(median(&mut []), None);
        assert_eq!(median(&mut [3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&mut [4.0, 1.0, 3.0, 2.0]), Some(2.5));
    }

    #[test]
    fn summary_per_edge() {
        let s = summarize(&sample(), &[256, 512, 1024]);
        assert_eq!(
            s[0],
            EdgeSummary {
                edge: 256,
                sdk_median_ms: Some(200.0),
                sdk_worst_ms: Some(300.0),
                sdk_images: 2,
                sdk_failures: 1,
                sdk_oversized: 1,
                cache_median_ms: Some(7.0),
                cache_worst_ms: Some(9.0),
                cache_hits: 3,
                cache_misses: 0,
            }
        );
        // A missing callback is a failure, not a timing; misses are not timed.
        assert_eq!(s[1].sdk_median_ms, Some(40.0));
        assert_eq!((s[1].sdk_failures, s[1].sdk_oversized), (1, 0));
        assert_eq!((s[1].cache_hits, s[1].cache_misses), (1, 1));
        assert_eq!(s[1].cache_worst_ms, Some(20.0));
        assert_eq!(
            s[2],
            EdgeSummary {
                edge: 1024,
                ..Default::default()
            }
        );
    }

    #[test]
    fn largest_and_report() {
        assert_eq!(largest(&sample()), Some((900000, 6000, 4000, 256)));
        let text = report(&sample(), &[256, 512]);
        assert!(text.contains("3 of 3 selected"));
        assert!(text.contains("Largest SDK JPEG: 6000x4000, 878 KB (requested 256)"));
        assert!(text.contains("1/2"));
        assert_eq!(largest(&json!({"photos":[]})), None);
    }
}
