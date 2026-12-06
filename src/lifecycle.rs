//! Stopping the detached companion from the command line (`stop` and `restart`).
use crate::{config::Paths, daemon::DRAIN_LIMIT, rpc};
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::time::Duration;

/// Last-resort advice when a companion cannot be asked to stop.
#[cfg(windows)]
pub const STOP_BY_HAND: &str = "end the `lightroom-mcp.exe` process in Task Manager";
#[cfg(not(windows))]
pub const STOP_BY_HAND: &str = "end the `lightroom-mcp` process in Activity Monitor";

/// After acknowledging, the companion only has to close its listener and release its lock.
const RELEASE_LIMIT: Duration = Duration::from_secs(15);

/// True once no companion owns the state directory or answers on its socket.
fn gone(paths: &Paths) -> Result<bool> {
    if rpc::daemon_running(paths)? {
        return Ok(false);
    }
    // A companion removes its socket before releasing its lock; a crashed one may
    // leave a stale socket file behind, which refuses connections.
    #[cfg(unix)]
    if paths.socket().exists() && std::os::unix::net::UnixStream::connect(paths.socket()).is_ok() {
        return Ok(false);
    }
    Ok(true)
}

/// Ask a running companion to shut down and wait until it has really gone.
/// Returns `{"stopped":false,...}` when none was running.
pub async fn stop(paths: &Paths) -> Result<Value> {
    if gone(paths)? {
        return Ok(json!({"stopped":false,"message":"No Lightroom MCP companion is running."}));
    }
    let reply = match rpc::shutdown(paths, DRAIN_LIMIT + Duration::from_secs(15)).await {
        Ok(reply) => reply,
        // It exited between the check and the request.
        Err(_) if gone(paths)? => {
            return Ok(json!({"stopped":false,"message":"No Lightroom MCP companion is running."}));
        }
        Err(e) => bail!(
            "The Lightroom MCP companion did not answer the shutdown request ({e:#}). Wait for active Lightroom work to finish and retry; as a last resort, {STOP_BY_HAND}."
        ),
    };
    if reply["ok"] != true {
        let code = reply["error"]["code"].as_str().unwrap_or("");
        if code == "UNKNOWN_METHOD" {
            bail!(
                "The running Lightroom MCP companion is an older release that cannot be stopped from the command line. Close Lightroom and your MCP clients, {STOP_BY_HAND}, then try again."
            );
        }
        bail!(
            "The companion refused to shut down: {}",
            reply["error"]["message"]
                .as_str()
                .unwrap_or("unknown error")
        );
    }
    let deadline = tokio::time::Instant::now() + RELEASE_LIMIT;
    while !gone(paths)? {
        if tokio::time::Instant::now() >= deadline {
            bail!(
                "The companion acknowledged shutdown but still holds its lock after {} seconds. Retry lightroom-mcp stop; as a last resort, {STOP_BY_HAND}.",
                RELEASE_LIMIT.as_secs()
            );
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let result = &reply["result"];
    Ok(json!({
        "stopped": true,
        "version": result["version"],
        "pid": result["pid"],
        "drained": result["drained"],
        "abandoned_requests": result["abandoned_requests"],
    }))
}

/// This release.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Semantic-version order of `MAJOR.MINOR.PATCH[-PRE][+BUILD]`; a pre-release sorts
/// before its release and build metadata is ignored. `None` when either is unparseable.
pub fn compare_versions(a: &str, b: &str) -> Option<std::cmp::Ordering> {
    fn parse(v: &str) -> Option<([u64; 3], Option<&str>)> {
        let v = v.split_once('+').map_or(v, |(core, _)| core);
        let (core, pre) = v.split_once('-').map_or((v, None), |(c, p)| (c, Some(p)));
        let mut parts = core.split('.').map(|n| {
            (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                .then(|| n.parse().ok())
                .flatten()
        });
        let core = [parts.next()??, parts.next()??, parts.next()??];
        let valid = |p: &str| {
            p.split('.')
                .all(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_alphanumeric()))
        };
        (parts.next().is_none() && pre.is_none_or(valid)).then_some((core, pre))
    }
    let ((a, a_pre), (b, b_pre)) = (parse(a)?, parse(b)?);
    Some(a.cmp(&b).then_with(|| match (a_pre, b_pre) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(a), Some(b)) => {
            // Numeric identifiers sort numerically and before alphanumeric ones.
            let key = |i: &str| {
                i.parse::<u64>()
                    .map_or((1, 0, i.to_owned()), |n| (0, n, String::new()))
            };
            a.split('.').map(key).cmp(b.split('.').map(key))
        }
    }))
}

/// What a starting client does about an already-running companion.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// Same release: use it.
    Proceed,
    /// Older and idle: stop it and start this release.
    Upgrade,
    /// Refuse with this message; nothing is touched.
    Refuse(String),
}

/// Decide how to treat a running companion of version `running`. `running_jobs`
/// is asked only for an older companion, so a newer one is never queried for work.
pub fn decide(running: &str, this: &str, running_jobs: impl FnOnce() -> usize) -> Decision {
    use std::cmp::Ordering;
    match compare_versions(running, this) {
        Some(Ordering::Equal) => Decision::Proceed,
        Some(Ordering::Less) if running_jobs() == 0 => Decision::Upgrade,
        Some(Ordering::Less) => Decision::Refuse(format!(
            "Lightroom MCP is still finishing an export or import, so the update from {running} to {this} will be applied once it is done: restart your AI app after it finishes. To update right away and interrupt it, run `lightroom-mcp restart`."
        )),
        Some(Ordering::Greater) => Decision::Refuse(format!(
            "This is an older copy of Lightroom MCP ({this}) than the one already running ({running}). Update this AI app's configuration to use @arc-photo/lightroom-mcp@latest (or install the latest release), then restart the app."
        )),
        None => Decision::Refuse(mismatch(running)),
    }
}

/// The message for a running companion that will not be replaced automatically.
pub fn mismatch(running: &str) -> String {
    format!(
        "A different version of the Lightroom MCP companion is running ({running}; this is {VERSION}). Run `lightroom-mcp restart` to replace it. If that fails, close Lightroom and your MCP clients and, as a last resort, {STOP_BY_HAND}."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cmp::Ordering::*;

    #[test]
    fn versions_follow_semantic_order() {
        for (a, b, order) in [
            ("1.0.0", "1.0.0", Equal),
            ("1.0.0", "1.0.1", Less),
            ("1.2.0", "1.10.0", Less),
            ("2.0.0", "1.99.99", Greater),
            ("1.0.0-rc.1", "1.0.0", Less),
            ("1.0.0-alpha", "1.0.0-alpha.1", Less),
            ("1.0.0-alpha.2", "1.0.0-alpha.10", Less),
            ("1.0.0-2", "1.0.0-alpha", Less),
            ("1.0.0-beta", "1.0.0-alpha", Greater),
            ("1.0.0+build.5", "1.0.0", Equal),
            ("0.9.0", "1.0.0", Less),
        ] {
            assert_eq!(compare_versions(a, b), Some(order), "{a} vs {b}");
        }
        for bad in [
            "",
            "1.0",
            "1.0.0.0",
            "v1.0.0",
            "1.x.0",
            "1.0.0-",
            "1.0.0-a..b",
            "unknown",
            "1.0.-1",
        ] {
            assert_eq!(compare_versions(bad, "1.0.0"), None, "{bad}");
        }
    }

    #[test]
    fn upgrade_decision() {
        let unasked = || -> usize { panic!("only an older companion is asked about its jobs") };
        assert_eq!(decide("1.0.0", "1.0.0", unasked), Decision::Proceed);
        assert_eq!(decide("1.0.0", "1.0.1", || 0), Decision::Upgrade);
        let Decision::Refuse(busy) = decide("1.0.0", "1.0.1", || 1) else {
            panic!()
        };
        assert!(busy.contains("export or import") && busy.contains("lightroom-mcp restart"));
        let Decision::Refuse(newer) = decide("9.9.9", "1.0.1", unasked) else {
            panic!()
        };
        assert!(newer.contains("older copy") && newer.contains("@arc-photo/lightroom-mcp@latest"));
        let Decision::Refuse(odd) = decide("unknown", "1.0.1", unasked) else {
            panic!()
        };
        assert!(odd.contains("different version"));
    }
}
