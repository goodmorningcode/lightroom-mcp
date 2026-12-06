#![forbid(unsafe_op_in_unsafe_fn)]
#[cfg(not(any(unix, windows)))]
compile_error!("Supported companion targets are Windows and Unix.");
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

/// Lightroom Classic exists only on macOS and Windows; Linux is for protocol development.
#[cfg(any(target_os = "macos", windows))]
pub mod install;

pub mod thumbnail;
