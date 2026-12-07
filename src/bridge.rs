use crate::{
    config::{Paths, atomic_json, check_mailbox_file},
    now,
};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::{sync::Arc, time::Duration};
use tokio::sync::{Mutex, Semaphore};
/// No Lightroom TCP listeners or long-lived shared network tokens.
/// Private file requests have atomic claims, durable receipts and bounded concurrency.
#[derive(Clone)]
pub struct Bridge {
    paths: Paths,
    slots: Arc<Semaphore>,
    operations: Arc<Mutex<HashMap<String, std::sync::Weak<Mutex<()>>>>>,
    poll: Duration,
    /// Whether to confirm the loaded plug-in's version before forwarding calls.
    verify_plugin: bool,
    /// The plug-in version Lightroom last reported through `lightroom_status`.
    plugin_version: Arc<std::sync::Mutex<Option<String>>>,
    /// An unclaimed request is withdrawn after this long unless Lightroom shows signs of life.
    claim_limit: Duration,
    /// When Lightroom last answered a request of this companion.
    answered: Arc<std::sync::Mutex<Option<std::time::Instant>>>,
}
/// Lightroom keeps a loaded plug-in until it restarts, so after an update the
/// companion may meet the previous plug-in. Relayed verbatim by the assistant.
pub const PLUGIN_UPDATE: &str =
    "Lightroom MCP was updated. Quit and reopen Lightroom Classic to finish the update.";
/// How long a call waits to learn the plug-in version before going ahead unverified
/// (Lightroom may simply be closed; the call then queues as it always has).
const PLUGIN_CHECK: u64 = 10;
/// Error code for a request Lightroom never claimed; the companion withdrew it, so it never ran.
pub const NOT_CONNECTED: &str = "LIGHTROOM_NOT_CONNECTED";
const NEVER_SEEN: &str = "Lightroom Classic is not connected. Open Lightroom Classic with a catalog. After installing or updating, quit and reopen it once so the plugin loads.";
const NOT_ANSWERING: &str = "Lightroom Classic is not answering. Make sure it is open, bring its window to the front and close any dialog, then try again.";
/// The plug-in rewrites `lightroom.json` every 5 s; six missed beats allow for a
/// throttled background Lightroom before an unclaimed request is withdrawn.
const ALIVE: Duration = Duration::from_secs(30);
impl Bridge {
    pub fn new(paths: Paths, poll_ms: u64) -> Self {
        Self {
            paths,
            slots: Arc::new(Semaphore::new(32)),
            operations: Arc::new(Mutex::new(HashMap::new())),
            poll: Duration::from_millis(poll_ms),
            verify_plugin: false,
            plugin_version: Arc::default(),
            // An idle plug-in claims within one poll (at most 1 s, ~25x slower in the
            // background); a live plug-in also keeps its heartbeat fresh, which defers this.
            claim_limit: Duration::from_millis(poll_ms * 10).max(Duration::from_secs(5)),
            answered: Arc::default(),
        }
    }
    #[cfg(test)]
    fn with_claim_limit(mut self, limit: Duration) -> Self {
        self.claim_limit = limit;
        self
    }
    /// How long ago Lightroom last showed a sign of life (heartbeat or answer), if ever.
    pub fn last_seen(&self) -> Option<Duration> {
        let beat = std::fs::metadata(self.paths.root.join("lightroom.json"))
            .and_then(|m| m.modified())
            .ok()
            .map(|t| t.elapsed().unwrap_or_default());
        let answer = self.answered.lock().ok()?.map(|t| t.elapsed());
        beat.into_iter().chain(answer).min()
    }
    pub fn connected(&self) -> bool {
        self.last_seen().is_some_and(|age| age < ALIVE)
    }
    /// Refuse calls while Lightroom runs a plug-in from another release.
    pub fn verifying_plugin(mut self) -> Self {
        self.verify_plugin = true;
        self
    }
    /// The plug-in version last reported by Lightroom, if any.
    pub fn plugin_version(&self) -> Option<String> {
        self.plugin_version.lock().ok()?.clone()
    }
    /// The user-facing problem when the loaded plug-in is from another release.
    pub fn version_problem(&self) -> Option<&'static str> {
        self.plugin_version()
            .filter(|v| v != crate::lifecycle::VERSION)
            .map(|_| PLUGIN_UPDATE)
    }
    fn observe(&self, status: &Value) {
        if let (Some(version), Ok(mut cached)) = (
            status["plugin_version"].as_str(),
            self.plugin_version.lock(),
        ) {
            *cached = Some(version.to_owned());
        }
    }
    /// Ask Lightroom which plug-in it runs, unless it already reported this release.
    async fn check_plugin(&self) -> Result<()> {
        if self.plugin_version().as_deref() == Some(crate::lifecycle::VERSION) {
            return Ok(());
        }
        let id = uuid::Uuid::new_v4().to_string();
        match self
            .exchange(&id, "lightroom_status", json!({}), PLUGIN_CHECK)
            .await
        {
            Ok(status) => self.observe(&status),
            Err(e) if e.to_string().starts_with(NOT_CONNECTED) => return Err(e),
            Err(_) => {}
        }
        if let Some(problem) = self.version_problem() {
            bail!(
                "PLUGIN_VERSION_MISMATCH: {problem} (Lightroom is running plug-in {}; the companion is {}.)",
                self.plugin_version().unwrap_or_default(),
                crate::lifecycle::VERSION
            );
        }
        Ok(())
    }
    pub async fn call(&self, action: &str, args: Value) -> Result<Value> {
        self.call_id(&uuid::Uuid::new_v4().to_string(), action, args, 90)
            .await
    }
    pub async fn call_id(
        &self,
        id: &str,
        action: &str,
        args: Value,
        seconds: u64,
    ) -> Result<Value> {
        if self.verify_plugin && action != "lightroom_status" {
            self.check_plugin().await?;
        }
        let result = self.exchange(id, action, args, seconds).await?;
        if action == "lightroom_status" {
            self.observe(&result);
        }
        Ok(result)
    }
    async fn exchange(&self, id: &str, action: &str, args: Value, seconds: u64) -> Result<Value> {
        ensure!(uuid::Uuid::parse_str(id).is_ok(), "Invalid operation ID");
        // Serialize retries of one operation ID, never unrelated photos/clients.
        let operation = {
            let mut operations = self.operations.lock().await;
            operations.retain(|_, lock| lock.strong_count() > 0);
            match operations.get(id).and_then(std::sync::Weak::upgrade) {
                Some(lock) => lock,
                None => {
                    let lock = Arc::new(Mutex::new(()));
                    operations.insert(id.to_owned(), Arc::downgrade(&lock));
                    lock
                }
            }
        };
        let _guard = operation.lock().await;
        let _slot = tokio::time::timeout(Duration::from_secs(2), self.slots.acquire())
            .await
            .map_err(|_| {
                anyhow::anyhow!(
                    "BUSY: 32 Lightroom requests are already in flight; retry after they finish"
                )
            })??;
        if matches!(action, "get_photo_preview" | "_comparison_preview") {
            crate::thumbnail::prepare(&self.paths)?;
        }
        let response = self.paths.spool("responses").join(format!("{id}.json"));
        let pending = self.paths.spool("requests").join(format!("{id}.json"));
        let running = self.paths.spool("running").join(format!("{id}.json"));
        if !response.exists() && !pending.exists() && !running.exists() {
            let request = json!({"version":1,"id":id,"action":action,"params":args,"created_at":now(),"expires_at":now()+seconds,"daemon_version":crate::lifecycle::VERSION});
            // Not durable: Lua claims it with an un-synced move anyway; a request lost to
            // power failure was never executed and leaves no receipt to contradict.
            crate::config::ephemeral_json(&pending, &request)?;
        }
        let started = tokio::time::Instant::now();
        let deadline = started + Duration::from_secs(seconds);
        let mut claimed = false;
        loop {
            if response.exists() {
                if let Ok(mut answered) = self.answered.lock() {
                    *answered = Some(std::time::Instant::now());
                }
                check_mailbox_file(&response, &self.paths.root)?;
                ensure!(
                    std::fs::metadata(&response)?.len() <= crate::rpc::MAX_FRAME as u64,
                    "Oversized Lightroom response"
                );
                let mut v: Value = serde_json::from_slice(&tokio::fs::read(&response).await?)?;
                ensure!(
                    v["id"] == id && v["version"] == 1,
                    "Lightroom response ID/version mismatch"
                );
                // Keep receipts: disconnects and process restarts must not cause blind replay.
                if v["ok"] != true {
                    let code = v["error"]["code"].as_str().unwrap_or("LIGHTROOM_ERROR");
                    let text = v["error"]["message"]
                        .as_str()
                        .unwrap_or("Unknown Lightroom error");
                    // The plugin's text already starts with its code.
                    let text = text
                        .strip_prefix(code)
                        .and_then(|t| t.strip_prefix(": "))
                        .unwrap_or(text);
                    bail!("{code}: {text} (operation_id={id})");
                }
                let result = v["result"].take();
                if matches!(action, "get_photo_preview" | "_comparison_preview") {
                    let file = result["image_file"].as_str().map(std::path::PathBuf::from);
                    let result = crate::thumbnail::response(
                        self.paths.clone(),
                        args["catalog_id"].clone(),
                        result,
                        args["size"].as_u64().unwrap_or(512).min(2000) as u32,
                    )
                    .await?;
                    if let Some(file) = file {
                        v["result"] = result.clone();
                        atomic_json(&response, &v)?;
                        let _ = std::fs::remove_file(file);
                    }
                    return Ok(result);
                }
                return Ok(result);
            }
            if !claimed && started.elapsed() >= self.claim_limit {
                let now = tokio::time::Instant::now();
                if !pending.exists() {
                    claimed = true;
                } else if now >= deadline || !self.connected() {
                    // Removal races the plug-in's claim (a rename): whoever wins decides.
                    match std::fs::remove_file(&pending) {
                        Ok(()) => {
                            let text = if self.last_seen().is_none() {
                                NEVER_SEEN
                            } else {
                                NOT_ANSWERING
                            };
                            bail!("{NOT_CONNECTED}: {text} The request did not run.");
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => claimed = true,
                        // Windows refuses while the plug-in reads it; decide on the next poll.
                        Err(_) => {}
                    }
                }
            }
            if tokio::time::Instant::now() >= deadline {
                bail!(
                    "OUTCOME_UNKNOWN: operation_id={id}. Do not repeat writes; inspect the receipt or use recover after checking Lightroom."
                );
            }
            // Preserve the fast path for short calls. A render lasting over a
            // second needs at most 20 receipt checks/s, not 200 per request.
            // Long calls trade at most 45 ms of detection latency for less I/O.
            let delay = receipt_poll(started.elapsed(), self.poll);
            tokio::time::sleep(
                delay.min(deadline.saturating_duration_since(tokio::time::Instant::now())),
            )
            .await;
        }
    }
    /// Inspect retained chunk checkpoints even when the final response is absent.
    pub fn operation(&self, id: &str) -> Result<Value> {
        ensure!(uuid::Uuid::parse_str(id).is_ok(), "Invalid operation ID");
        let read = |path: &std::path::Path| -> Result<Value> {
            check_mailbox_file(path, &self.paths.root)?;
            ensure!(
                std::fs::metadata(path)?.len() <= crate::rpc::MAX_FRAME as u64,
                "Receipt too large"
            );
            Ok(serde_json::from_slice(&std::fs::read(path)?)?)
        };
        let final_path = self.paths.spool("responses").join(format!("{id}.json"));
        let receipt = if final_path.exists() {
            Some(read(&final_path)?)
        } else {
            None
        };
        let mut chunks = std::collections::BTreeMap::<u64, Value>::new();
        let prefix = format!("{id}.chunk-");
        let mut bytes = 0;
        for entry in std::fs::read_dir(self.paths.spool("responses"))? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !name.starts_with(&prefix) || !name.ends_with(".json") {
                continue;
            }
            let v = read(&entry.path())?;
            ensure!(
                v["operation_id"] == id && v["version"] == 1,
                "Invalid chunk receipt"
            );
            let chunk = v["chunk"]
                .as_u64()
                .filter(|n| *n > 0 && *n <= 1000)
                .context("Invalid chunk number")?;
            let rank = |v: &Value| match v["phase"].as_str() {
                Some("completed") => 3,
                Some("applying") => 2,
                Some("prepared") => 1,
                _ => 0,
            };
            ensure!(rank(&v) > 0, "Invalid checkpoint phase");
            bytes += serde_json::to_vec(&v)?.len();
            ensure!(bytes <= crate::rpc::MAX_FRAME, "Progress too large");
            if chunks.get(&chunk).is_none_or(|old| rank(&v) > rank(old)) {
                chunks.insert(chunk, v);
            }
        }
        let running = self
            .paths
            .spool("running")
            .join(format!("{id}.json"))
            .exists();
        let pending = self
            .paths
            .spool("requests")
            .join(format!("{id}.json"))
            .exists();
        ensure!(
            receipt.is_some() || !chunks.is_empty() || running || pending,
            "Unknown operation"
        );
        let state = if receipt.is_some() {
            "finished"
        } else if running {
            "running_or_interrupted"
        } else if pending {
            "queued"
        } else {
            "outcome_unknown"
        };
        Ok(
            json!({"job_id":id,"operation_id":id,"kind":"lightroom_operation","state":state,"receipt":receipt,"chunks":chunks.into_values().collect::<Vec<_>>(),"note":"An applying checkpoint without completion is uncertain. Inspect Lightroom; never blindly replay."}),
        )
    }
    pub fn cancel(&self, id: &str) -> Result<()> {
        ensure!(uuid::Uuid::parse_str(id).is_ok(), "Invalid operation ID");
        atomic_json(
            &self.paths.spool("cancel").join(format!("{id}.json")),
            &json!({"cancel":true}),
        )
    }
}

/// Short-then-backoff poll: 5 ms for the first 100 ms, 20 ms until 1 s, then 50 ms
/// (never above `ceiling`, never below 5 ms). Shared by every file-mailbox wait.
pub(crate) fn receipt_poll(elapsed: Duration, ceiling: Duration) -> Duration {
    let millis = if elapsed < Duration::from_millis(100) {
        5
    } else if elapsed < Duration::from_secs(1) {
        20
    } else {
        50
    };
    Duration::from_millis(millis).min(ceiling.max(Duration::from_millis(5)))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Answer every request like a plug-in of `version`; returns the actions seen.
    fn fake_plugin(paths: &Paths, version: &'static str) -> Arc<std::sync::Mutex<Vec<String>>> {
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (paths, log) = (paths.clone(), seen.clone());
        std::thread::spawn(move || {
            loop {
                for entry in std::fs::read_dir(paths.spool("requests"))
                    .unwrap()
                    .flatten()
                {
                    let Ok(bytes) = std::fs::read(entry.path()) else {
                        continue;
                    };
                    let Ok(request) = serde_json::from_slice::<Value>(&bytes) else {
                        continue;
                    };
                    let (Some(id), Some(action)) =
                        (request["id"].as_str(), request["action"].as_str())
                    else {
                        continue;
                    };
                    let (id, action) = (id.to_owned(), action.to_owned());
                    if paths.spool("responses").join(format!("{id}.json")).exists() {
                        continue;
                    }
                    log.lock().unwrap().push(action.clone());
                    let result = json!({"plugin_version":version,"action":action});
                    atomic_json(
                        &paths.spool("responses").join(format!("{id}.json")),
                        &json!({"version":1,"id":id,"ok":true,"result":result}),
                    )
                    .unwrap();
                    let _ = std::fs::remove_file(entry.path());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        seen
    }
    #[tokio::test]
    async fn calls_fail_early_while_lightroom_runs_another_plugin_release() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: temp.path().join("state"),
        };
        paths.init().unwrap();
        let seen = fake_plugin(&paths, "0.9.0");
        let bridge = Bridge::new(paths.clone(), 5).verifying_plugin();
        let error = bridge
            .call("set_rating", json!({}))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with("PLUGIN_VERSION_MISMATCH: ") && error.contains(PLUGIN_UPDATE),
            "{error}"
        );
        // The write never reached the old plug-in; status still reports the mismatch.
        assert_eq!(*seen.lock().unwrap(), ["lightroom_status"]);
        let status = bridge.call("lightroom_status", json!({})).await.unwrap();
        assert_eq!(status["plugin_version"], "0.9.0");
        assert_eq!(bridge.version_problem(), Some(PLUGIN_UPDATE));
    }
    #[tokio::test]
    async fn a_matching_plugin_is_checked_once() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: temp.path().join("state"),
        };
        paths.init().unwrap();
        let seen = fake_plugin(&paths, crate::lifecycle::VERSION);
        let bridge = Bridge::new(paths.clone(), 5).verifying_plugin();
        for _ in 0..2 {
            assert_eq!(
                bridge.call("set_rating", json!({})).await.unwrap()["action"],
                "set_rating"
            );
        }
        assert_eq!(
            *seen.lock().unwrap(),
            ["lightroom_status", "set_rating", "set_rating"]
        );
        assert_eq!(bridge.version_problem(), None);
    }
    fn spool() -> (tempfile::TempDir, Paths) {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: temp.path().join("state"),
        };
        paths.init().unwrap();
        (temp, paths)
    }
    #[tokio::test]
    async fn an_unclaimed_write_is_withdrawn_and_fails_fast() {
        let (_temp, paths) = spool();
        let bridge = Bridge::new(paths.clone(), 50)
            .verifying_plugin()
            .with_claim_limit(Duration::from_millis(200));
        let started = std::time::Instant::now();
        let error = bridge
            .call("set_rating", json!({}))
            .await
            .unwrap_err()
            .to_string();
        // The version check fails first; the write itself is never queued.
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(
            error,
            format!("{NOT_CONNECTED}: {NEVER_SEEN} The request did not run.")
        );
        assert_eq!(
            std::fs::read_dir(paths.spool("requests")).unwrap().count(),
            0
        );
        assert!(!bridge.connected());
        let id = uuid::Uuid::new_v4().to_string();
        let error = Bridge::new(paths.clone(), 50)
            .with_claim_limit(Duration::from_millis(200))
            .call_id(&id, "set_rating", json!({}), 90)
            .await
            .unwrap_err()
            .to_string();
        assert!(error.starts_with(NOT_CONNECTED), "{error}");
        assert!(
            bridge.operation(&id).is_err(),
            "withdrawn requests leave nothing"
        );
    }
    #[tokio::test]
    async fn a_live_plugin_defers_withdrawal_until_the_deadline() {
        let (_temp, paths) = spool();
        std::fs::write(paths.root.join("lightroom.json"), "{}").unwrap();
        let bridge = Bridge::new(paths.clone(), 50).with_claim_limit(Duration::from_millis(100));
        assert!(bridge.connected());
        let started = std::time::Instant::now();
        let error = bridge
            .call_id(
                &uuid::Uuid::new_v4().to_string(),
                "set_rating",
                json!({}),
                1,
            )
            .await
            .unwrap_err()
            .to_string();
        assert!(started.elapsed() >= Duration::from_secs(1));
        assert_eq!(
            error,
            format!("{NOT_CONNECTED}: {NOT_ANSWERING} The request did not run.")
        );
        assert_eq!(
            std::fs::read_dir(paths.spool("requests")).unwrap().count(),
            0
        );
    }
    #[tokio::test]
    async fn a_request_claimed_before_the_limit_keeps_waiting() {
        let (_temp, paths) = spool();
        // Wide margins: a loaded CI machine can stall a thread for a few hundred milliseconds.
        let bridge = Bridge::new(paths.clone(), 50).with_claim_limit(Duration::from_millis(1500));
        let id = uuid::Uuid::new_v4().to_string();
        let plugin = {
            let (paths, id) = (paths.clone(), id.clone());
            std::thread::spawn(move || {
                let name = format!("{id}.json");
                std::thread::sleep(Duration::from_millis(150));
                std::fs::rename(
                    paths.spool("requests").join(&name),
                    paths.spool("running").join(&name),
                )
                .unwrap();
                std::thread::sleep(Duration::from_millis(1700));
                atomic_json(
                    &paths.spool("responses").join(&name),
                    &json!({"version":1,"id":id,"ok":true,"result":{"done":true}}),
                )
                .unwrap();
            })
        };
        let result = bridge
            .call_id(&id, "set_rating", json!({}), 5)
            .await
            .unwrap();
        plugin.join().unwrap();
        assert_eq!(result["done"], true);
        assert!(bridge.connected());
    }
    #[test]
    fn plugin_release_matches_the_companion() {
        let file = |name: &str| {
            std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("plugin/LightroomMCP.lrplugin")
                    .join(name),
            )
            .unwrap()
        };
        let v = crate::lifecycle::VERSION;
        assert!(file("Util.lua").contains(&format!("U.VERSION='{v}'")));
        let (major, rest) = v.split_once('.').unwrap();
        let (minor, patch) = rest.split_once('.').unwrap();
        let patch = patch.split(['-', '+']).next().unwrap();
        assert!(file("Info.lua").contains(&format!(
            "VERSION={{major={major},minor={minor},revision={patch},"
        )));
    }
    #[test]
    fn receipt_wait_keeps_fast_calls_responsive_and_bounds_long_call_io() {
        let ceiling = Duration::from_millis(100);
        let mut elapsed = Duration::ZERO;
        let mut checks = 0;
        while elapsed < Duration::from_secs(10) {
            let delay = receipt_poll(elapsed, ceiling);
            if elapsed < Duration::from_millis(100) {
                assert_eq!(delay, Duration::from_millis(5));
            }
            assert!(delay <= Duration::from_millis(50));
            elapsed += delay;
            checks += 1;
        }
        // Fixed 5 ms polling required 2,000 sleeps over this synthetic wait.
        assert_eq!(checks, 245);
        assert_eq!(
            receipt_poll(Duration::from_secs(2), Duration::ZERO),
            Duration::from_millis(5)
        );
    }
    #[test]
    fn progress_preserves_uncertain_chunks_without_a_final_receipt() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: temp.path().join("state"),
        };
        paths.init().unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let bridge = Bridge::new(paths.clone(), 5);
        for (chunk, phase) in [
            (1, "prepared"),
            (1, "applying"),
            (1, "completed"),
            (2, "applying"),
        ] {
            atomic_json(
                &paths
                    .spool("responses")
                    .join(format!("{id}.chunk-{chunk}-{phase}.json")),
                &json!({"version":1,"operation_id":id,"chunk":chunk,"phase":phase,"photos":[]}),
            )
            .unwrap();
        }
        let result = bridge.operation(&id).unwrap();
        assert_eq!(result["chunks"][0]["phase"], "completed");
        assert_eq!(result["chunks"][1]["phase"], "applying");
        assert_eq!(result["state"], "outcome_unknown");
        assert!(!paths.spool("requests").join(format!("{id}.json")).exists());
        assert!(bridge.operation("../outside").is_err());
    }
    #[tokio::test]
    async fn unrelated_requests_reach_lightroom_before_either_completes() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: temp.path().join("state"),
        };
        paths.init().unwrap();
        let bridge = Bridge::new(paths.clone(), 50);
        let ids = [
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
        ];
        let mut tasks = Vec::new();
        for id in &ids {
            let b = bridge.clone();
            let id = id.clone();
            tasks.push(tokio::spawn(async move {
                b.call_id(&id, "get_develop_settings", json!({"photo_id":id}), 2)
                    .await
            }));
        }
        let deadline = tokio::time::Instant::now() + Duration::from_secs(1);
        while !ids
            .iter()
            .all(|id| paths.spool("requests").join(format!("{id}.json")).exists())
        {
            assert!(
                tokio::time::Instant::now() < deadline,
                "Independent requests were globally serialized"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        for id in &ids {
            atomic_json(
                &paths.spool("responses").join(format!("{id}.json")),
                &json!({"id":id,"version":1,"ok":true,"result":{"id":id}}),
            )
            .unwrap();
        }
        for task in tasks {
            assert!(task.await.unwrap().is_ok());
        }
    }
    #[tokio::test]
    async fn retained_receipt_prevents_duplicate_operation_replay() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: temp.path().join("state"),
        };
        paths.init().unwrap();
        let bridge = Bridge::new(paths.clone(), 50);
        let id = uuid::Uuid::new_v4().to_string();
        atomic_json(
            &paths.spool("responses").join(format!("{id}.json")),
            &json!({"id":id,"version":1,"ok":true,"result":{"done":true}}),
        )
        .unwrap();
        let (a, b) = tokio::join!(
            bridge.call_id(&id, "set_rating", json!({}), 1),
            bridge.call_id(&id, "set_rating", json!({}), 1)
        );
        assert_eq!(a.unwrap(), b.unwrap());
        assert!(!paths.spool("requests").join(format!("{id}.json")).exists());
    }
}
