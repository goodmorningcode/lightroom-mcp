use crate::config::Paths;
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, BufReader};
#[cfg(unix)]
use tokio::{io::AsyncWriteExt, net::UnixStream};
pub const MAX_FRAME: usize = 8 * 1024 * 1024;
/// A bounded newline frame. take() bounds allocation even when no newline arrives.
pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut BufReader<R>) -> Result<Value> {
    use tokio::io::AsyncBufReadExt;
    let mut line = Vec::new();
    let n = reader
        .take((MAX_FRAME + 1) as u64)
        .read_until(b'\n', &mut line)
        .await?;
    ensure!(
        n > 0 && n <= MAX_FRAME && line.last() == Some(&b'\n'),
        "Invalid or oversized RPC frame"
    );
    Ok(serde_json::from_slice(&line)?)
}
/// Whether a companion holds `daemon.lock`. A shared lock conflicts only with the
/// companion's exclusive lock, never with another client making the same check.
pub fn daemon_running(paths: &Paths) -> Result<bool> {
    let lock_path = paths.root.join("daemon.lock");
    if std::fs::symlink_metadata(&lock_path).is_err() {
        return Ok(false);
    }
    crate::config::check_mailbox_file(&lock_path, &paths.root)
        .context("Cannot inspect companion lock")?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(lock_path)?;
    match fs2::FileExt::try_lock_shared(&lock) {
        Ok(()) => {
            let _ = fs2::FileExt::unlock(&lock);
            Ok(false)
        }
        Err(e)
            if e.kind() == std::io::ErrorKind::WouldBlock
                || e.raw_os_error() == fs2::lock_contended_error().raw_os_error() =>
        {
            Ok(true)
        }
        Err(e) => Err(e).context("Cannot inspect companion lock"),
    }
}

/// Ask the companion to shut down. Like a health check, this leaves no receipt behind.
pub async fn shutdown(paths: &Paths, wait: std::time::Duration) -> Result<Value> {
    #[cfg(unix)]
    return tokio::time::timeout(wait, call(paths, "shutdown", serde_json::json!({})))
        .await
        .context("Companion did not answer the shutdown request")?;
    #[cfg(windows)]
    return mailbox(paths, "shutdown", serde_json::json!({}), wait, false)
        .await
        .context("Companion did not answer the shutdown request");
}

#[cfg(unix)]
pub async fn call(paths: &Paths, method: &str, params: Value) -> Result<Value> {
    let stream = UnixStream::connect(paths.socket())
        .await
        .context("Companion is not running. Run lightroom-mcp daemon")?;
    let (r, mut w) = stream.into_split();
    let mut data = serde_json::to_vec(&serde_json::json!({"method":method,"params":params}))?;
    ensure!(data.len() < MAX_FRAME, "RPC request too large");
    data.push(b'\n');
    w.write_all(&data).await?;
    tokio::time::timeout(
        std::time::Duration::from_secs(1800),
        read_frame(&mut BufReader::new(r)),
    )
    .await?
}

/// A bounded health check that leaves nothing behind for later inspection.
#[cfg(unix)]
pub async fn probe(paths: &Paths, wait: std::time::Duration) -> Result<Value> {
    query(paths, "doctor", serde_json::json!({}), wait).await
}
/// A bounded read-only request that, like a health check, leaves nothing behind.
#[cfg(unix)]
pub async fn query(
    paths: &Paths,
    method: &str,
    params: Value,
    wait: std::time::Duration,
) -> Result<Value> {
    tokio::time::timeout(wait, call(paths, method, params)).await?
}

/// Windows uses the same protected-directory trust boundary as the Lightroom
/// adapter. No TCP port, bearer token or named-pipe ACL fallback is needed.
#[cfg(windows)]
pub async fn call(paths: &Paths, method: &str, params: Value) -> Result<Value> {
    mailbox(
        paths,
        method,
        params,
        std::time::Duration::from_secs(1800),
        true,
    )
    .await
}
/// A bounded health check. Unlike tool calls, its request and receipt are removed.
#[cfg(windows)]
pub async fn probe(paths: &Paths, wait: std::time::Duration) -> Result<Value> {
    query(paths, "doctor", serde_json::json!({}), wait).await
}
/// A bounded read-only request whose request and receipt are removed.
#[cfg(windows)]
pub async fn query(
    paths: &Paths,
    method: &str,
    params: Value,
    wait: std::time::Duration,
) -> Result<Value> {
    mailbox(paths, method, params, wait, false).await
}
/// Removes a health check's mailbox files, also when its future is dropped.
#[cfg(windows)]
struct Discard(Vec<std::path::PathBuf>);
#[cfg(windows)]
impl Drop for Discard {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}
#[cfg(windows)]
async fn mailbox(
    paths: &Paths,
    method: &str,
    params: Value,
    wait: std::time::Duration,
    retain: bool,
) -> Result<Value> {
    use crate::config::{check_mailbox_file, ephemeral_json};
    use std::time::Instant;
    paths.load()?;
    ensure!(
        daemon_running(paths)?,
        "Companion is not running. Run lightroom-mcp daemon"
    );
    let id = uuid::Uuid::new_v4().to_string();
    let request = serde_json::json!({"version":1,"id":id,"method":method,"params":params,"expires_at":crate::now()+wait.as_secs()+1});
    ensure!(
        serde_json::to_vec(&request)?.len() < MAX_FRAME,
        "RPC request too large"
    );
    let pending = paths.spool("rpc-requests").join(format!("{id}.json"));
    let response = paths.spool("rpc-results").join(format!("{id}.json"));
    let _discard = Discard(if retain {
        Vec::new()
    } else {
        vec![pending.clone(), response.clone()]
    });
    // Not durable: a request lost to power failure was never executed (its client is
    // gone too). The daemon's reply stays durable because rpc-receipt reads it.
    ephemeral_json(&pending, &request)?;
    let start = Instant::now();
    loop {
        if response.exists() {
            check_mailbox_file(&response, &paths.root)?;
            ensure!(
                std::fs::metadata(&response)?.len() <= MAX_FRAME as u64,
                "RPC response too large"
            );
            let value: Value = serde_json::from_slice(&std::fs::read(&response)?)?;
            ensure!(
                value["version"] == 1 && value["id"] == id,
                "RPC response identity mismatch"
            );
            // Retain the receipt so a client disconnect never turns a write into a blind retry.
            return Ok(value["response"].clone());
        }
        if start.elapsed() >= wait {
            ensure!(retain, "Companion did not answer the health check");
            anyhow::bail!(
                "OUTCOME_UNKNOWN: request {id}. Inspect lightroom-mcp rpc-receipt {id}; do not blindly repeat a write."
            );
        }
        let ceiling = std::time::Duration::from_millis(50);
        tokio::time::sleep(crate::bridge::receipt_poll(start.elapsed(), ceiling)).await;
    }
}
