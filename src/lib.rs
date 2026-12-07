#![forbid(unsafe_op_in_unsafe_fn)]
#[cfg(not(any(unix, windows)))]
compile_error!("Supported companion targets are Windows and Unix.");
pub mod analysis;
pub mod bridge;
pub mod comparison;
pub mod config;
pub mod contact_sheet;
pub mod contracts;
pub mod daemon;
pub mod decisions;
pub mod imports;
pub mod jobs;
pub mod lifecycle;
pub mod matching;
pub mod mcp;
pub mod preview_cache;
pub mod rpc;
pub mod store;
#[cfg(windows)]
pub mod windows;

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
pub fn ok(result: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"ok": true, "result": result})
}
pub fn error(code: &str, message: impl AsRef<str>) -> serde_json::Value {
    serde_json::json!({"ok": false, "error": {"code": code, "message": message.as_ref()}})
}

/// Values inside these keys are data (Develop values, exact preconditions)
/// and keep their nulls and false values. Matches U.OPAQUE in Util.lua.
const OPAQUE: &[&str] = &[
    "settings",
    "changed",
    "expected_settings",
    "develop",
    "develop_settings",
    "edit_preferences",
    "values",
    "spot",
    "expected_spot",
    "geometry",
    "expected_geometry",
    "mask",
    "ranges",
    "differences",
    "effects",
    "lightroom_version",
    "exif_raw",
    "lens_blur",
];
/// Tool results omit nulls, empty lists and false defaults.
pub fn prune(value: &mut serde_json::Value) {
    use serde_json::Value;
    match value {
        Value::Array(items) => items.iter_mut().for_each(prune),
        Value::Object(map) => {
            map.retain(|_, v| {
                !(v.is_null()
                    || *v == Value::Bool(false)
                    || v.as_array().is_some_and(Vec::is_empty))
            });
            for (key, v) in map.iter_mut() {
                if !OPAQUE.contains(&key.as_str()) {
                    prune(v);
                }
            }
        }
        _ => {}
    }
}

/// Lightroom Classic exists only on macOS and Windows; Linux is for protocol development.
#[cfg(any(target_os = "macos", windows))]
pub mod install;

pub mod thumbnail;
