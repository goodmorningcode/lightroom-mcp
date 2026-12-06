use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use lightroom_mcp::{
    config::{Paths, atomic_json},
    rpc,
};
use serde_json::{Value, json};
use std::io::{IsTerminal, Write};
mod bench;

#[derive(Parser)]
#[command(
    version,
    about = "Local Lightroom Classic MCP server and export companion"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}
#[derive(Subcommand)]
enum Command {
    /// Create private state and a safe default configuration (does not overwrite it).
    Init,
    /// Install the bundled plugin and companion at a stable per-user path.
    #[cfg(any(target_os = "macos", windows))]
    Install,
    /// Print an MCP client configuration using this exact executable path.
    McpConfig,
    /// Own the Lightroom connection and persistent job worker. Run separately from MCP.
    Daemon,
    /// Stop the background companion, letting a running Lightroom request finish first.
    Stop,
    /// Stop and start the companion again, e.g. after editing config.json or upgrading.
    Restart,
    /// MCP stdio endpoint. On macOS and Windows, installs the plugin and starts the companion automatically.
    Stdio,
    /// Show whether the companion and Lightroom are connected, the version and the allowed folders.
    Doctor,
    /// Invoke one allowlisted tool. Args is a JSON object, not shell/Lua code.
    Call {
        name: String,
        #[arg(default_value = "{}")]
        args: String,
    },
    /// List recent export jobs and their state.
    Jobs,
    /// Show one job.
    Job { id: String },
    /// Resume a paused job using its existing operation/session identities.
    Retry { id: String },
    /// Cancel a job. Files already written are kept.
    Cancel { id: String },
    /// Show the recorded outcome of one Lightroom operation.
    Receipt { operation_id: String },
    /// Inspect a retained Windows local RPC receipt after a client timeout (kept for 24 hours).
    RpcReceipt { request_id: String },
    /// Release an orphaned Lua claim, only with Lightroom closed. Does not replay it.
    Recover { operation_id: String },
    /// Time Lightroom's thumbnail SDK and the preview cache separately for the selected photos (read-only diagnostic).
    BenchPreviews {
        /// Photos from the current selection to measure (1..50).
        #[arg(long, default_value_t = 8)]
        limit: u64,
        /// Comma-separated long edges in pixels.
        #[arg(long, value_delimiter = ',', default_value = "256,512,1024,2048")]
        edges: Vec<u64>,
        /// Print the full measurements as JSON.
        #[arg(long)]
        json: bool,
        /// Instead: nudge Exposure2012 of the active photo by 0.01 and time fresh pixels (then restore it).
        #[arg(long)]
        after_edit: bool,
    },
}
fn bench_error(e: anyhow::Error) -> anyhow::Error {
    let text = format!("{e:#}");
    if text.contains("os error 2") || text.contains("os error 61") {
        anyhow::anyhow!(
            "The Lightroom MCP companion is not running: start it with lightroom-mcp restart, then open Lightroom ({text})"
        )
    } else if text.contains("NO_SELECTION") {
        anyhow::anyhow!("Nothing is selected: select photos in Lightroom's Library grid first")
    } else if text.contains("LIGHTROOM_NOT_CONNECTED") || text.contains("NO_CATALOG") {
        anyhow::anyhow!(
            "Lightroom is not connected: open Lightroom Classic with the Lightroom MCP plug-in enabled and a catalog loaded ({text})"
        )
    } else {
        e
    }
}
fn print(v: &Value) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(v)?);
    Ok(())
}
async fn request(p: &Paths, m: &str, v: Value) -> Result<Value> {
    let r = rpc::call(p, m, v).await?;
    ensure!(
        r["ok"] == true,
        "{}",
        r["error"]["message"].as_str().unwrap_or("Companion error")
    );
    Ok(r["result"].clone())
}
async fn tool(p: &Paths, n: &str, a: Value) -> Result<Value> {
    request(p, "tool", json!({"name":n,"arguments":a})).await
}
fn confirm(word: &str) -> Result<()> {
    ensure!(
        std::io::stdin().is_terminal(),
        "Approval requires an interactive local terminal"
    );
    eprint!("Type {word} to continue: ");
    std::io::stderr().flush()?;
    let mut s = String::new();
    std::io::stdin().read_line(&mut s)?;
    ensure!(s.trim() == word, "Not confirmed");
    Ok(())
}
#[tokio::main]
async fn main() -> Result<()> {
    // SAFETY: set once before creating any state; this restricts new Unix files.
    #[cfg(unix)]
    unsafe {
        libc::umask(0o077);
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "lightroom_mcp=info".into()),
        )
        .with_writer(std::io::stderr)
        // The detached companion logs to a file; keep escape codes out of it.
        .with_ansi(std::io::stderr().is_terminal())
        .init();
    let cli = Cli::parse();
    let p = Paths::default_home()?;
    match cli.command.unwrap_or(Command::Stdio) {
        Command::Init => {
            p.init()?;
            print(
                &json!({"state_directory":p.root,"next":"Optionally edit config.json (allowed_roots, poll_ms). On macOS and Windows, lightroom-mcp install sets up the Lightroom plug-in and starts the companion automatically."}),
            )
        }
        #[cfg(any(target_os = "macos", windows))]
        Command::Install => {
            let _setup = lightroom_mcp::install::setup_lock(&p).await?;
            lightroom_mcp::install::check_running_version(&p).await?;
            print(&lightroom_mcp::install::install(&p)?)
        }
        Command::McpConfig => print(
            &json!({"mcpServers":{"lightroom-mcp":{"command":std::env::current_exe()?,"args":["stdio"]}}}),
        ),
        Command::Daemon => lightroom_mcp::daemon::run(p).await,
        Command::Stop => print(&lightroom_mcp::lifecycle::stop(&p).await?),
        Command::Restart => {
            #[cfg(any(target_os = "macos", windows))]
            {
                // Held across stop and start, so no client starts a companion in between.
                let _setup = lightroom_mcp::install::setup_lock(&p).await?;
                let stopped = lightroom_mcp::lifecycle::stop(&p).await?;
                lightroom_mcp::install::prepare(&p)?;
                lightroom_mcp::install::ensure_daemon(&p).await?;
                let doctor = request(&p, "doctor", json!({})).await?;
                print(&json!({
                    "restarted": true,
                    "previous": stopped,
                    "version": doctor["version"],
                    "pid": doctor["pid"],
                    "allowed_roots": doctor["allowed_roots"],
                }))
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            {
                let stopped = lightroom_mcp::lifecycle::stop(&p).await?;
                print(&json!({
                    "restarted": false,
                    "previous": stopped,
                    "next": "On Linux the companion is started manually: run lightroom-mcp daemon",
                }))
            }
        }
        Command::Stdio => {
            #[cfg(any(target_os = "macos", windows))]
            {
                let _setup = lightroom_mcp::install::setup_lock(&p).await?;
                lightroom_mcp::install::check_running_version(&p).await?;
                lightroom_mcp::install::prepare(&p)?;
                lightroom_mcp::install::ensure_daemon(&p).await?;
            }
            p.load()?;
            lightroom_mcp::mcp::run(p).await
        }
        Command::Doctor => print(&request(&p, "doctor", json!({})).await?),
        Command::Call { name, args } => print(
            &tool(
                &p,
                &name,
                serde_json::from_str(&args).context("Args must be JSON")?,
            )
            .await?,
        ),
        Command::Jobs => print(&tool(&p, "list_jobs", json!({})).await?),
        Command::Job { id } => print(&tool(&p, "get_job", json!({"job_id":id})).await?),
        Command::Retry { id } => print(&request(&p, "retry", json!({"job_id":id})).await?),
        Command::Cancel { id } => print(&tool(&p, "cancel_job", json!({"job_id":id})).await?),
        Command::Receipt { operation_id } => {
            print(&request(&p, "receipt", json!({"operation_id":operation_id})).await?)
        }
        Command::RpcReceipt { request_id } => {
            p.load()?;
            ensure!(
                uuid::Uuid::parse_str(&request_id).is_ok(),
                "Invalid request ID"
            );
            let f = p.spool("rpc-results").join(format!("{request_id}.json"));
            lightroom_mcp::config::check_mailbox_file(&f, &p.root)?;
            ensure!(
                std::fs::metadata(&f)?.len() <= rpc::MAX_FRAME as u64,
                "Receipt too large"
            );
            print(&serde_json::from_slice(&std::fs::read(f)?)?)
        }
        Command::BenchPreviews {
            limit,
            edges,
            json,
            after_edit,
        } => {
            if after_edit {
                let phase = |name: &'static str| {
                    let p = &p;
                    async move {
                        request(p, "bench_after_edit", json!({"phase":name}))
                            .await
                            .map_err(bench_error)
                    }
                };
                let info = phase("info").await?;
                eprintln!(
                    "Will change and restore Exposure2012 (4 history steps, net zero) on {} {}; takes about 45 seconds...",
                    info["photo_ref"].as_str().unwrap_or("?"),
                    info["file_format"].as_str().unwrap_or("")
                );
                let a = phase("A").await?;
                let b = phase("B").await?;
                let all = json!({"photo":info,"phase_a":a,"phase_b":b});
                return if json {
                    print(&all)
                } else {
                    print!("{}", bench::after_edit_report(&all));
                    Ok(())
                };
            }
            eprintln!("Measuring; each SDK request may wait up to 15 seconds...");
            let r = request(&p, "bench_previews", json!({"limit":limit,"edges":edges}))
                .await
                .map_err(bench_error)?;
            if json {
                print(&r)
            } else {
                print!("{}", bench::report(&r, &edges));
                Ok(())
            }
        }
        Command::Recover { operation_id } => {
            p.load()?;
            ensure!(
                uuid::Uuid::parse_str(&operation_id).is_ok(),
                "Invalid operation ID"
            );
            eprintln!(
                "Close Lightroom completely first. Inspect the photo/export to determine whether it changed. This records OUTCOME_UNKNOWN and unblocks the queue; it never retries the operation."
            );
            confirm("LIGHTROOM IS CLOSED")?;
            let claim = p.spool("running").join(format!("{operation_id}.json"));
            ensure!(claim.exists(), "No running claim with this ID");
            lightroom_mcp::config::check_mailbox_file(&claim, &p.root)?;
            let receipt = p.spool("responses").join(format!("{operation_id}.json"));
            ensure!(
                !receipt.exists(),
                "A receipt already exists; inspect it before recovery"
            );
            atomic_json(
                &receipt,
                &json!({"version":1,"id":operation_id,"ok":false,"error":{"code":"OUTCOME_UNKNOWN","message":"Orphaned operation was explicitly released. Inspect Lightroom before creating another operation."}}),
            )?;
            lightroom_mcp::config::private_dir(&p.spool("quarantine"))?;
            std::fs::rename(
                claim,
                p.spool("quarantine").join(format!("{operation_id}.json")),
            )?;
            print(&json!({"operation_id":operation_id,"released":true,"replayed":false}))
        }
    }
}
