use crate::{
    bridge::Bridge,
    config::{self, Paths, atomic_json, check_mailbox_file},
    contracts,
    jobs::Jobs,
    rpc,
    store::Store,
};
use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use serde_json::{Value, json};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Semaphore, watch};
#[cfg(unix)]
use tokio::{
    io::{AsyncWriteExt, BufReader},
    net::UnixListener,
};

/// How long `shutdown` waits for requests already running to finish. Interactive
/// Lightroom calls (settings, previews, metadata) complete in seconds; anything
/// slower is a durable job, which is checkpointed in SQLite and is resumed with
/// `retry` after the next start rather than drained here.
pub const DRAIN_LIMIT: Duration = Duration::from_secs(30);
/// Retained Windows RPC receipts older than this are deleted.
pub const RECEIPT_RETENTION: Duration = Duration::from_secs(24 * 60 * 60);
const RECEIPT_PRUNE_INTERVAL: Duration = Duration::from_secs(60 * 60);

/// Shared shutdown state. `exit` flips once the shutdown reply has been delivered.
struct Lifecycle {
    stopping: AtomicBool,
    in_flight: AtomicUsize,
    exit: watch::Sender<bool>,
}
impl Lifecycle {
    fn new() -> Self {
        Self {
            stopping: AtomicBool::new(false),
            in_flight: AtomicUsize::new(0),
            exit: watch::channel(false).0,
        }
    }
    /// Count a request as running unless shutdown has begun. Counting before checking
    /// means a drain can never miss a request that slipped past the check.
    fn enter(self: &Arc<Self>) -> Option<InFlight> {
        self.in_flight.fetch_add(1, Ordering::SeqCst);
        let guard = InFlight(self.clone());
        (!self.stopping.load(Ordering::SeqCst)).then_some(guard)
    }
    /// Refuse new work, then wait (bounded) for running requests. Returns how many remain.
    async fn drain(&self, limit: Duration) -> usize {
        self.stopping.store(true, Ordering::SeqCst);
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let left = self.in_flight.load(Ordering::SeqCst);
            if left == 0 || tokio::time::Instant::now() >= deadline {
                return left;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    fn finish(&self) {
        self.exit.send_replace(true);
    }
}
struct InFlight(Arc<Lifecycle>);
impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Clone)]
struct App {
    jobs: Jobs,
    life: Arc<Lifecycle>,
}
fn text<'a>(v: &'a Value, k: &str) -> Result<&'a str> {
    v[k].as_str().with_context(|| format!("Missing {k}"))
}
impl App {
    async fn tool(&self, name: &str, mut args: Value) -> Result<Value> {
        let contract = contracts::validate(name, &args)?;
        if name == "import_photos" {
            let roots = self.jobs.config.allowed_roots.clone();
            let input = args.clone();
            let manifest =
                tokio::task::spawn_blocking(move || crate::imports::plan(&input, &roots)).await??;
            let operation = uuid::Uuid::new_v4().to_string();
            return self
                .jobs
                .bridge
                .call_id(&operation, "_import_photos", manifest, 900)
                .await;
        }
        // Path policy is set locally; an MCP caller cannot extend allowed roots.
        for k in ["source_path", "copy_to", "destination", "destination_dir"] {
            if let Some(s) = args.get(k).and_then(Value::as_str) {
                args[k] = json!(config::authorized_path(s, &self.jobs.config.allowed_roots)?);
            }
        }
        match name {
            "capture_edit_baseline" => crate::comparison::capture(&self.jobs, args).await,
            "compare_photo_edit" => crate::comparison::compare(&self.jobs, args).await,
            "accept_edit_comparison" => crate::comparison::accept(&self.jobs.paths, args),
            "analyze_photos" => crate::analysis::analyze(&self.jobs, args).await,
            "match_reference" => crate::matching::run(&self.jobs, args).await,
            "create_contact_sheet" => crate::contact_sheet::create(&self.jobs, args).await,
            "get_photo_preview" => crate::preview_cache::preview(&self.jobs, args).await,
            "apply_photo_decisions" => self.jobs.photo_decisions(args).await,
            "export_photos" => self.jobs.create("export", args).await,
            "get_job" => {
                let id = text(&args, "job_id")?;
                match self.jobs.store.get(id).await {
                    Ok(job) => {
                        let mut value = job.public();
                        if job.kind == "photo_decisions"
                            && let Some(item) = job.items.first()
                            && let Ok(progress) = self.jobs.bridge.operation(&item.operation_id)
                        {
                            value["progress"] = progress;
                        }
                        Ok(value)
                    }
                    Err(_) => self.jobs.bridge.operation(id),
                }
            }
            "list_jobs" => Ok(
                json!({"jobs":self.jobs.store.list(args["limit"].as_u64().unwrap_or(20)).await?.iter().map(|j|j.list_entry()).collect::<Vec<_>>()}),
            ),
            "cancel_job" => {
                let id = text(&args, "job_id")?;
                match self.jobs.store.get(id).await {
                    Ok(_) => {
                        self.jobs.store.cancel(id).await?;
                        let job = self.jobs.store.get(id).await?;
                        let ids = job
                            .items
                            .iter()
                            .filter(|i| i.stage == "rendering" || i.stage == "applying")
                            .map(|i| &i.operation_id)
                            .collect::<std::collections::HashSet<_>>();
                        for operation in ids {
                            self.jobs.bridge.cancel(operation)?;
                        }
                    }
                    Err(_) => {
                        let operation = self.jobs.bridge.operation(id)?;
                        ensure!(
                            ["queued", "running_or_interrupted"]
                                .contains(&operation["state"].as_str().unwrap_or("")),
                            "Operation is no longer pending/running"
                        );
                        self.jobs.bridge.cancel(id)?;
                    }
                }
                Ok(
                    json!({"job_id":id,"cancellation_requested":true,"note":"Cancellation is best-effort between stages; completed work is not undone."}),
                )
            }
            _ => {
                ensure!(
                    contract.backend == "lightroom",
                    "Unimplemented companion tool"
                );
                let mut result = self.jobs.bridge.call(name, args.clone()).await?;
                if name == "lightroom_status" {
                    result["daemon_version"] = json!(crate::lifecycle::VERSION);
                    if let Some(problem) = self.jobs.bridge.version_problem() {
                        result["plugin_update_required"] = json!(problem);
                    }
                }
                if name == "export_photo_metadata" {
                    finish_metadata_export(&args, &mut result, &self.jobs.config.allowed_roots)?;
                }
                Ok(result)
            }
        }
    }
    async fn dispatch(&self, method: &str, p: Value) -> Result<Value> {
        match method {
            "tool" => {
                let mut result = self
                    .tool(
                        text(&p, "name")?,
                        p.get("arguments").cloned().unwrap_or(json!({})),
                    )
                    .await?;
                crate::prune(&mut result);
                Ok(result)
            }
            "retry" => Ok(self.jobs.store.requeue(text(&p, "job_id")?).await?.public()),
            // Local CLI diagnostic only; not a tool, so MCP and `call` cannot reach it.
            "bench_after_edit" => {
                crate::preview_cache::after_edit(&self.jobs, text(&p, "phase")?).await
            }
            "bench_previews" => {
                let limit = p["limit"].as_u64().unwrap_or(8);
                let edges = match p.get("edges") {
                    Some(v) => serde_json::from_value::<Vec<u64>>(v.clone())?,
                    None => vec![256, 512, 1024, 2048],
                };
                ensure!(
                    (1..=50).contains(&limit)
                        && (1..=8).contains(&edges.len())
                        && edges.iter().all(|e| (64..=4096).contains(e)),
                    "INVALID_ARGUMENT: limit must be 1..50 and edges 1..8 values of 64..4096"
                );
                crate::preview_cache::benchmark(&self.jobs, limit, edges).await
            }
            "receipt" => self.jobs.bridge.operation(text(&p, "operation_id")?),
            "doctor" => Ok(
                json!({"version":env!("CARGO_PKG_VERSION"),"pid":std::process::id(),"state_directory":self.jobs.paths.root,"allowed_roots":self.jobs.config.allowed_roots,"pending_operations":count(&self.jobs.paths,"requests"),"running_operations":count(&self.jobs.paths,"running"),"lightroom":if self.jobs.bridge.connected() {"connected"} else {"not connected"},"lightroom_seen_seconds_ago":self.jobs.bridge.last_seen().map(|d| d.as_secs()),"plugin_version":self.jobs.bridge.plugin_version(),"plugin_update_required":self.jobs.bridge.version_problem(),"transport":"private-file-mailbox"}),
            ),
            _ => bail!("UNKNOWN_METHOD"),
        }
    }
    async fn envelope(&self, m: &str, p: Value) -> Value {
        if m == "shutdown" {
            let abandoned = self.life.drain(DRAIN_LIMIT).await;
            if abandoned > 0 {
                tracing::warn!(
                    abandoned,
                    "Shutting down with requests still running; their receipts record the outcome"
                );
            }
            tracing::info!("Companion shutting down on request");
            return crate::ok(
                json!({"version":env!("CARGO_PKG_VERSION"),"pid":std::process::id(),"drained":abandoned==0,"abandoned_requests":abandoned}),
            );
        }
        let Some(_running) = self.life.enter() else {
            return crate::error("SHUTTING_DOWN", "SHUTTING_DOWN: The companion is stopping");
        };
        match self.dispatch(m, p).await {
            Ok(v) => crate::ok(v),
            Err(e) => {
                let message = e.to_string();
                let code = message
                    .split(':')
                    .next()
                    .filter(|c| {
                        !c.is_empty() && c.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
                    })
                    .unwrap_or("OPERATION_FAILED");
                crate::error(code, &message)
            }
        }
    }
    /// Native UI has a restricted mailbox, separate from tools exposed to the model.
    async fn native_loop(self) {
        loop {
            let result = self.native_tick().await;
            if let Err(e) = result {
                tracing::warn!(error=%e,"Native mailbox request failed");
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    async fn native_tick(&self) -> Result<()> {
        let mut entries = std::fs::read_dir(self.jobs.paths.spool("native"))?
            .filter_map(|e| e.ok())
            .collect::<Vec<_>>();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries.into_iter().take(8) {
            let path = entry.path();
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if path.extension().and_then(|s| s.to_str()) != Some("json")
                || uuid::Uuid::parse_str(id).is_err()
            {
                continue;
            }
            // One unusable request must not block the requests behind it.
            if let Err(e) = self.native_one(&path, id).await {
                tracing::warn!(error=%e,request=%id,"Rejected native request");
                quarantine(
                    &self.jobs.paths,
                    &path,
                    &format!("native-rejected-{id}.json"),
                );
            }
        }
        Ok(())
    }
    /// Handle one native request. Errors before the claim leave the file for quarantine.
    async fn native_one(&self, path: &Path, id: &str) -> Result<()> {
        let paths = &self.jobs.paths;
        check_mailbox_file(path, &paths.root)?;
        ensure!(
            std::fs::metadata(path)?.len() < rpc::MAX_FRAME as u64,
            "Native request too large"
        );
        let target = paths.spool("native-results").join(format!("{id}.json"));
        if target.exists() {
            std::fs::remove_file(path)?;
            return Ok(());
        }
        let request: Value = serde_json::from_slice(&std::fs::read(path)?)?;
        ensure!(
            request["version"] == 1 && request["id"] == id,
            "Invalid native request envelope"
        );
        let method = text(&request, "method")?;
        let params = request.get("params").cloned().unwrap_or(json!({}));
        let permitted = method == "doctor";
        // Claim before any effects. On daemon crash, do not replay native approvals/plans.
        let claim = paths.spool("native-running").join(format!("{id}.json"));
        std::fs::rename(path, &claim)?;
        let response = if !permitted {
            crate::error("FORBIDDEN", "Native method not allowed")
        } else if request["expires_at"].as_u64().unwrap_or(0) < crate::now() {
            crate::error("EXPIRED", "Native request expired")
        } else {
            self.envelope(method, params).await
        };
        atomic_json(&target, &json!({"version":1,"id":id,"response":response}))?;
        std::fs::remove_file(claim)?;
        Ok(())
    }
}
/// Move an unusable spool file aside (or, failing that, delete it) so it is not retried.
fn quarantine(paths: &Paths, path: &Path, name: &str) {
    if std::fs::symlink_metadata(path).is_ok()
        && std::fs::rename(path, paths.spool("quarantine").join(name)).is_err()
    {
        let _ = std::fs::remove_file(path);
    }
}
/// Requests claimed by a previous process have unknown outcomes; they are never
/// replayed. Each gets an OUTCOME_UNKNOWN receipt (unless one was already published)
/// and is quarantined. A file that cannot be handled is quarantined without a receipt
/// rather than preventing start-up.
fn sweep_claims(paths: &Paths, running: &str, results: &str, prefix: &str, message: &str) {
    let Ok(entries) = std::fs::read_dir(paths.spool(running)) else {
        return;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_owned();
        if uuid::Uuid::parse_str(&id).is_err() {
            continue;
        }
        let outcome = (|| -> Result<()> {
            check_mailbox_file(&path, &paths.root)?;
            let receipt = paths.spool(results).join(format!("{id}.json"));
            // A crash after receipt publication must not replace a known outcome.
            if !receipt.exists() {
                atomic_json(
                    &receipt,
                    &json!({"version":1,"id":id,"response":crate::error("OUTCOME_UNKNOWN",message)}),
                )?;
            }
            Ok(())
        })();
        if let Err(e) = &outcome {
            tracing::warn!(error=%e,request=%id,"Could not record an interrupted request");
        }
        quarantine(paths, &path, &format!("{prefix}-{id}.json"));
    }
}
/// Delete retained RPC receipts older than `max_age`. Returns how many were removed.
fn prune_receipts(dir: &Path, max_age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.filter_map(|e| e.ok()) {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        // Receipts and the staging files of interrupted atomic writes.
        if !(name.ends_with(".json") || name.ends_with(".tmp")) {
            continue;
        }
        let old = std::fs::symlink_metadata(&path)
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > max_age);
        if old && std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}
async fn prune_loop(paths: Paths) {
    loop {
        let dir = paths.spool("rpc-results");
        let removed = tokio::task::spawn_blocking(move || prune_receipts(&dir, RECEIPT_RETENTION))
            .await
            .unwrap_or(0);
        if removed > 0 {
            tracing::info!(removed, "Pruned expired local RPC receipts");
        }
        tokio::time::sleep(RECEIPT_PRUNE_INTERVAL).await;
    }
}
fn count(p: &Paths, kind: &str) -> usize {
    std::fs::read_dir(p.spool(kind))
        .map(|i| {
            i.filter_map(|e| e.ok())
                .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("json"))
                .count()
        })
        .unwrap_or(0)
}
pub async fn run(paths: Paths) -> Result<()> {
    let config = paths.load()?;
    let lock = config::open_private(
        &paths.root.join("daemon.lock"),
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false),
    )?;
    // A client checking liveness holds this lock for an instant; a real owner keeps it.
    let mut attempts = 0;
    while let Err(e) = lock.try_lock_exclusive() {
        attempts += 1;
        if attempts == 10 {
            return Err(e).context("Another companion already owns the state directory");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for k in [
        "native-running",
        "quarantine",
        "rpc-requests",
        "rpc-running",
        "rpc-results",
    ] {
        config::private_dir(&paths.spool(k))?;
    }
    let jobs = Jobs {
        store: Store::new(paths.root.join("state.sqlite"))?,
        bridge: Bridge::new(paths.clone(), config.poll_ms).verifying_plugin(),
        paths: paths.clone(),
        config,
    };
    jobs.store.recover_startup().await?;
    // Crashed native requests have unknown outcomes, not an invitation to replay.
    sweep_claims(
        &paths,
        "native-running",
        "native-results",
        "native",
        "Companion restarted during native request. Inspect list_jobs before repeating.",
    );
    let app = App {
        jobs: jobs.clone(),
        life: Arc::new(Lifecycle::new()),
    };
    let worker = tokio::spawn(jobs.run_loop());
    let native = tokio::spawn(app.clone().native_loop());
    let prune = tokio::spawn(prune_loop(paths.clone()));
    let result = serve(&paths, app).await;
    worker.abort();
    native.abort();
    prune.abort();
    drop(lock);
    tracing::info!("Companion stopped");
    result
}
/// Validate a staged metadata replacement before Rust finalizes it on any platform.
fn finish_metadata_export(
    args: &Value,
    result: &mut Value,
    roots: &[std::path::PathBuf],
) -> Result<()> {
    let Some(staged) = result.get("staged_path").and_then(Value::as_str) else {
        return Ok(());
    };
    ensure!(
        args["overwrite"] == true,
        "Unexpected staged metadata replacement"
    );
    let target = config::authorized_path(text(args, "destination")?, roots)?;
    let stage = config::authorized_path(staged, roots)?;
    ensure!(
        stage.parent() == target.parent(),
        "Staged metadata must be beside its destination"
    );
    let name = stage
        .file_name()
        .and_then(|n| n.to_str())
        .context("Invalid staging filename")?;
    let prefix = format!(
        "{}.",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .context("Invalid target filename")?
    );
    let id = name
        .strip_prefix(&prefix)
        .and_then(|n| n.strip_suffix(".staged"))
        .context("Invalid metadata staging name")?;
    ensure!(
        uuid::Uuid::parse_str(id).is_ok(),
        "Invalid metadata staging ID"
    );
    let m = std::fs::symlink_metadata(&stage)?;
    ensure!(
        m.is_file() && !config::is_link(&m) && Some(m.len()) == result["bytes"].as_u64(),
        "Invalid staged metadata file"
    );
    config::atomic_replace(&stage, &target)?;
    result
        .as_object_mut()
        .context("Invalid metadata result")?
        .remove("staged_path");
    Ok(())
}
#[cfg(unix)]
async fn serve(paths: &Paths, app: App) -> Result<()> {
    let socket = paths.socket();
    paths.check_socket()?;
    if socket.exists() {
        std::fs::remove_file(&socket)?;
    }
    let listener = UnixListener::bind(&socket)?;
    std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600))?;
    let slots = Arc::new(Semaphore::new(32));
    let mut exit = app.life.exit.subscribe();
    tracing::info!("Companion ready; private Unix socket");
    loop {
        tokio::select! {
            _=tokio::signal::ctrl_c()=>break,
            _=exit.wait_for(|done|*done)=>break,
            connection=listener.accept()=>{
                let (stream,_)=connection?;
                let Ok(permit)=slots.clone().try_acquire_owned() else {drop(stream);continue};
                let app=app.clone();tokio::spawn(async move{
                    let _permit=permit;let(r,mut w)=stream.into_split();
                    let request=tokio::time::timeout(Duration::from_secs(10),rpc::read_frame(&mut BufReader::new(r))).await;
                    let shutdown=matches!(&request,Ok(Ok(v)) if v["method"]=="shutdown");
                    let response=match request {
                        Ok(Ok(v))=>match v["method"].as_str(){Some(m)=>app.envelope(m,v.get("params").cloned().unwrap_or(json!({}))).await,None=>crate::error("INVALID_REQUEST","Missing method")},
                        _=>crate::error("INVALID_REQUEST","Malformed, oversized or incomplete request"),
                    };
                    if let Ok(mut bytes)=serde_json::to_vec(&response){
                        if bytes.len()>rpc::MAX_FRAME-1{bytes=serde_json::to_vec(&crate::error("RESULT_TOO_LARGE","Operation may have completed. Reduce result size; do not blindly repeat writes.")).unwrap();}
                        bytes.push(b'\n');let _=w.write_all(&bytes).await;
                    }
                    // Exit only once the reply has been handed to the client.
                    if shutdown&&response["ok"]==true {let _=w.shutdown().await;app.life.finish();}
                });
            }
        }
    }
    drop(listener);
    let _ = std::fs::remove_file(socket);
    Ok(())
}
#[cfg(windows)]
async fn serve(paths: &Paths, app: App) -> Result<()> {
    // Claimed requests from a previous process are never re-executed automatically.
    sweep_claims(
        paths,
        "rpc-running",
        "rpc-results",
        "rpc",
        "Companion restarted while executing this call; inspect jobs and Lightroom before repeating.",
    );
    let slots = Arc::new(Semaphore::new(32));
    let mut exit = app.life.exit.subscribe();
    tracing::info!("Companion ready; ACL-protected Windows local mailbox");
    // Poll fast right after traffic (follow-up calls), back off to 50 ms when idle.
    let started = tokio::time::Instant::now();
    let mut last_seen = started
        .checked_sub(Duration::from_secs(60))
        .unwrap_or(started);
    loop {
        let delay = crate::bridge::receipt_poll(last_seen.elapsed(), Duration::from_millis(50));
        tokio::select! {
            _=tokio::signal::ctrl_c()=>break,
            _=exit.wait_for(|done|*done)=>break,
            _=tokio::time::sleep(delay)=>{}
        }
        let mut entries = std::fs::read_dir(paths.spool("rpc-requests"))?
            .filter_map(|e| e.ok())
            .collect::<Vec<_>>();
        if !entries.is_empty() {
            last_seen = tokio::time::Instant::now();
        }
        entries.sort_by_key(|e| e.file_name());
        for entry in entries.into_iter().take(32) {
            let path = entry.path();
            let id = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_owned();
            if path.extension().and_then(|s| s.to_str()) != Some("json")
                || uuid::Uuid::parse_str(&id).is_err()
            {
                continue;
            }
            let Ok(permit) = slots.clone().try_acquire_owned() else {
                break;
            };
            let target = paths.spool("rpc-results").join(format!("{id}.json"));
            let claim = paths.spool("rpc-running").join(format!("{id}.json"));
            // One unusable request must not stop the companion or the requests behind it.
            if let Err(e) = check_mailbox_file(&path, &paths.root) {
                // A client may withdraw an unanswered health check at any moment.
                if path.exists() {
                    tracing::warn!(error=%e,request=%id,"Rejected local RPC request");
                    let rejected = paths
                        .spool("quarantine")
                        .join(format!("rpc-rejected-{id}.json"));
                    if std::fs::rename(&path, rejected).is_err() {
                        let _ = std::fs::remove_file(&path);
                    }
                }
                continue;
            }
            if target.exists() {
                let _ = std::fs::remove_file(&path);
                continue;
            }
            // Withdrawn, or briefly held by a scanner: the next pass retries it.
            if std::fs::rename(&path, &claim).is_err() {
                continue;
            }
            let app = app.clone();
            tokio::spawn(async move {
                let _permit = permit;
                let request = (|| -> Result<Value> {
                    ensure!(
                        std::fs::metadata(&claim)?.len() < rpc::MAX_FRAME as u64,
                        "Oversized request"
                    );
                    Ok(serde_json::from_slice(&std::fs::read(&claim)?)?)
                })();
                let shutdown = matches!(&request, Ok(v) if v["method"] == "shutdown");
                let response = match request {
                    Ok(v) if v["version"] == 1 && v["id"] == id => {
                        if v["expires_at"].as_u64().unwrap_or(0) < crate::now() {
                            crate::error("EXPIRED", "Request expired before execution")
                        } else if let Some(method) = v["method"].as_str() {
                            app.envelope(method, v.get("params").cloned().unwrap_or(json!({})))
                                .await
                        } else {
                            crate::error("INVALID_REQUEST", "Missing method")
                        }
                    }
                    _ => crate::error(
                        "INVALID_REQUEST",
                        "Malformed, oversized or mismatched request",
                    ),
                };
                let shutdown = shutdown && response["ok"] == true;
                let mut envelope = json!({"version":1,"id":id,"response":response});
                if serde_json::to_vec(&envelope)
                    .map(|v| v.len())
                    .unwrap_or(usize::MAX)
                    > rpc::MAX_FRAME
                {
                    envelope = json!({"version":1,"id":id,"response":crate::error("RESULT_TOO_LARGE","Operation may have completed; do not blindly retry writes.")});
                }
                match atomic_json(&target, &envelope) {
                    Ok(()) => {
                        let _ = std::fs::remove_file(claim);
                    }
                    Err(e) => {
                        tracing::error!(error=%e,"Could not persist local RPC result; claim retained")
                    }
                }
                // The reply file is durable (atomic_json) before the mailbox loop ends.
                if shutdown {
                    app.life.finish();
                }
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (tempfile::TempDir, App) {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: temp.path().join("state"),
        };
        paths.init().unwrap();
        for k in ["native-running", "quarantine", "rpc-running", "rpc-results"] {
            config::private_dir(&paths.spool(k)).unwrap();
        }
        let config = paths.load().unwrap();
        let jobs = Jobs {
            store: Store::new(paths.root.join("state.sqlite")).unwrap(),
            bridge: Bridge::new(paths.clone(), config.poll_ms),
            paths,
            config,
        };
        (
            temp,
            App {
                jobs,
                life: Arc::new(Lifecycle::new()),
            },
        )
    }

    fn native_request(paths: &Paths, id: &str, body: &[u8]) {
        let staged = paths.spool("native").join(format!(".{id}.tmp"));
        config::atomic_write(&staged, body).unwrap();
        std::fs::rename(staged, paths.spool("native").join(format!("{id}.json"))).unwrap();
    }

    #[tokio::test]
    async fn bad_native_request_is_quarantined_and_later_requests_still_run() {
        let (_temp, app) = app();
        let paths = app.jobs.paths.clone();
        // Sorted first, so it used to stop the whole pass.
        let bad = "00000000-0000-4000-8000-000000000000";
        let good = "ffffffff-ffff-4fff-bfff-ffffffffffff";
        native_request(&paths, bad, b"not json");
        let request = json!({"version":1,"id":good,"method":"doctor","params":{},"expires_at":crate::now()+60});
        native_request(&paths, good, &serde_json::to_vec(&request).unwrap());
        app.native_tick().await.unwrap();
        assert!(
            paths
                .spool("quarantine")
                .join(format!("native-rejected-{bad}.json"))
                .exists()
        );
        assert!(!paths.spool("native").join(format!("{bad}.json")).exists());
        let receipt: Value = serde_json::from_slice(
            &std::fs::read(paths.spool("native-results").join(format!("{good}.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(receipt["response"]["ok"], true);
        assert!(receipt["response"]["result"]["allowed_roots"].is_array());
        assert_eq!(receipt["response"]["result"]["lightroom"], "not connected");
        assert!(receipt["response"]["result"]["lightroom_seen_seconds_ago"].is_null());
        std::fs::write(paths.root.join("lightroom.json"), "{}").unwrap();
        let doctor = app.dispatch("doctor", json!({})).await.unwrap();
        assert_eq!(doctor["lightroom"], "connected");
        assert_eq!(doctor["lightroom_seen_seconds_ago"], 0);
    }

    #[test]
    fn startup_sweep_survives_an_unusable_claim() {
        let (_temp, app) = app();
        let paths = &app.jobs.paths;
        let bad = "00000000-0000-4000-8000-000000000000";
        let good = "ffffffff-ffff-4fff-bfff-ffffffffffff";
        // A directory where a claim file should be cannot be checked or recorded.
        std::fs::create_dir(paths.spool("native-running").join(format!("{bad}.json"))).unwrap();
        config::atomic_write(
            &paths.spool("native-running").join(format!("{good}.json")),
            b"{}",
        )
        .unwrap();
        sweep_claims(
            paths,
            "native-running",
            "native-results",
            "native",
            "restarted",
        );
        let receipt: Value = serde_json::from_slice(
            &std::fs::read(paths.spool("native-results").join(format!("{good}.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(receipt["response"]["error"]["code"], "OUTCOME_UNKNOWN");
        assert!(
            !paths
                .spool("native-results")
                .join(format!("{bad}.json"))
                .exists()
        );
        assert_eq!(
            std::fs::read_dir(paths.spool("native-running"))
                .unwrap()
                .count(),
            0
        );
        assert!(
            paths
                .spool("quarantine")
                .join(format!("native-{bad}.json"))
                .exists()
        );
    }

    #[test]
    fn prunes_only_expired_receipts() {
        let temp = tempfile::tempdir().unwrap();
        let old = temp
            .path()
            .join("11111111-1111-4111-8111-111111111111.json");
        let fresh = temp
            .path()
            .join("22222222-2222-4222-8222-222222222222.json");
        let other = temp.path().join("keep.txt");
        for f in [&old, &fresh, &other] {
            std::fs::write(f, b"{}").unwrap();
        }
        let past = std::time::SystemTime::now() - Duration::from_secs(25 * 60 * 60);
        for f in [&old, &other] {
            std::fs::File::options()
                .write(true)
                .open(f)
                .unwrap()
                .set_modified(past)
                .unwrap();
        }
        assert_eq!(prune_receipts(temp.path(), RECEIPT_RETENTION), 1);
        assert!(!old.exists() && fresh.exists() && other.exists());
        assert_eq!(
            prune_receipts(&temp.path().join("missing"), RECEIPT_RETENTION),
            0
        );
    }

    #[tokio::test]
    async fn shutdown_waits_for_running_requests_and_refuses_new_ones() {
        let (_temp, app) = app();
        let running = app.life.enter().unwrap();
        let mut exit = app.life.exit.subscribe();
        let stopper = tokio::spawn({
            let app = app.clone();
            async move { app.envelope("shutdown", json!({})).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!stopper.is_finished());
        let refused = app.envelope("doctor", json!({})).await;
        assert_eq!(refused["error"]["code"], "SHUTTING_DOWN");
        drop(running);
        let reply = stopper.await.unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["result"]["drained"], true);
        assert_eq!(reply["result"]["abandoned_requests"], 0);
        // The transport, not the handler, signals exit once the reply is delivered.
        assert!(!*exit.borrow_and_update());
    }

    #[tokio::test]
    async fn drain_is_bounded() {
        let (_temp, app) = app();
        let _stuck = app.life.enter().unwrap();
        assert_eq!(app.life.drain(Duration::from_millis(100)).await, 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn shutdown_over_the_socket_replies_and_releases_it() {
        let temp = tempfile::Builder::new()
            .prefix("lr-")
            .tempdir_in("/tmp")
            .unwrap();
        let paths = Paths {
            root: temp.path().join("s"),
        };
        paths.init().unwrap();
        let daemon = tokio::spawn(run(paths.clone()));
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !rpc::daemon_running(&paths).unwrap() || !paths.socket().exists() {
            assert!(tokio::time::Instant::now() < deadline);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let stopped = crate::lifecycle::stop(&paths).await.unwrap();
        assert_eq!(stopped["stopped"], true);
        assert_eq!(stopped["drained"], true);
        tokio::time::timeout(Duration::from_secs(5), daemon)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(!paths.socket().exists() && !rpc::daemon_running(&paths).unwrap());
        assert_eq!(
            crate::lifecycle::stop(&paths).await.unwrap()["stopped"],
            false
        );
    }
}
