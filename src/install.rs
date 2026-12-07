//! Self-contained per-user installation on macOS and Windows.
//! No downloads, no administrator rights and no client-config rewrites.
use crate::{
    config::{self, Paths},
    rpc,
};
use anyhow::{Context, Result, bail, ensure};
use fs2::FileExt;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

include!(concat!(env!("OUT_DIR"), "/plugin_files.rs"));

const EXE: &str = if cfg!(windows) { ".exe" } else { "" };
/// A Windows mailbox round trip includes durable writes and two polling intervals.
const PROBE: Duration = Duration::from_millis(if cfg!(windows) { 2000 } else { 500 });

/// Per-user locations. They come from the environment, never from known-folder
/// APIs, so tests can isolate an installation by overriding it.
pub struct Layout {
    /// Lightroom Classic loads every `.lrplugin` in this folder at startup.
    modules: PathBuf,
    /// Holds `bin/` and the generated `mcp.json`.
    base: PathBuf,
}

fn env_dir(name: &str) -> Result<PathBuf> {
    let dir = PathBuf::from(std::env::var_os(name).with_context(|| format!("{name} is not set"))?);
    ensure!(dir.is_absolute(), "{name} must be an absolute path");
    Ok(dir)
}

impl Layout {
    pub fn from_env() -> Result<Self> {
        #[cfg(windows)]
        let (roaming, local) = (env_dir("APPDATA")?, env_dir("LOCALAPPDATA")?);
        #[cfg(not(windows))]
        let (roaming, local) = {
            let support = env_dir("HOME")?.join("Library").join("Application Support");
            (support.clone(), support)
        };
        Ok(Self {
            modules: roaming.join("Adobe").join("Lightroom").join("Modules"),
            base: local.join("LightroomMCP"),
        })
    }
    fn plugin(&self) -> PathBuf {
        self.modules.join("LightroomMCP.lrplugin")
    }
}

/// Hold the file for the duration of the installation/startup operation.
fn lock_file(paths: &Paths, name: &str) -> Result<fs::File> {
    config::private_dir(&paths.root)?;
    config::open_private(
        &paths.root.join(name),
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false),
    )
}

/// Windows reports a held lock as ERROR_LOCK_VIOLATION, not as WouldBlock.
fn contended(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::WouldBlock
        || error.raw_os_error() == fs2::lock_contended_error().raw_os_error()
}

async fn lock_until(lock: &fs::File, deadline: tokio::time::Instant, busy: &str) -> Result<()> {
    loop {
        match lock.try_lock_exclusive() {
            Ok(()) => return Ok(()),
            Err(e) if contended(&e) => {
                ensure!(tokio::time::Instant::now() < deadline, "{busy}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Serialize the version check, plugin setup and daemon launch across new clients.
pub async fn setup_lock(paths: &Paths) -> Result<fs::File> {
    let lock = lock_file(paths, "setup.lock")?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    lock_until(&lock, deadline, "Setup is busy; retry shortly").await?;
    Ok(lock)
}

fn plugin_matches(target: &Path) -> bool {
    PLUGIN_FILES.iter().all(|(name, bytes)| {
        let path = target.join(name);
        fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && !config::is_link(&m))
            && fs::read(path).is_ok_and(|data| data == *bytes)
    })
}

/// Virus scanners and indexers briefly hold new Windows files open.
fn rename_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match fs::rename(from, to) {
            Err(e)
                if cfg!(windows)
                    && attempt < 4
                    && matches!(e.raw_os_error(), Some(5 | 32 | 33)) =>
            {
                std::thread::sleep(Duration::from_millis(25 << attempt));
                attempt += 1;
            }
            result => return result,
        }
    }
}

/// The plugin folder is replaced by two renames of complete folders: the installed
/// plugin is always either the previous one or the new one, never a mixture.
fn install_plugin_at(layout: &Layout, paths: &Paths) -> Result<PathBuf> {
    fs::create_dir_all(&layout.modules)?;
    let target = layout.plugin();
    let existing = fs::symlink_metadata(&target).ok();
    if let Some(meta) = &existing {
        ensure!(
            meta.is_dir() && !config::is_link(meta),
            "Refusing to replace a linked or non-directory plugin: {}",
            target.display()
        );
        if plugin_matches(&target)
            && fs::read(target.join("bridge-home.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
                .is_some_and(|v| v["state_directory"] == json!(paths.root))
        {
            return Ok(target);
        }
    }
    let in_use = || {
        format!(
            "Could not replace the Lightroom plugin at {}. Close Lightroom Classic and retry",
            target.display()
        )
    };
    let stage = layout
        .modules
        .join(format!(".LightroomMCP-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&stage)?;
    let result = (|| -> Result<()> {
        for (name, bytes) in PLUGIN_FILES {
            config::atomic_write(&stage.join(name), bytes)?;
        }
        config::atomic_json(
            &stage.join("bridge-home.json"),
            &json!({"state_directory":paths.root}),
        )?;
        let mut backup = None;
        if existing.is_some() {
            let backups = paths.root.join("plugin-backups");
            config::private_dir(&backups)?;
            let saved = backups.join(format!("{}.lrplugin", uuid::Uuid::new_v4()));
            rename_retry(&target, &saved).with_context(in_use)?;
            backup = Some(saved);
        }
        if let Err(error) = rename_retry(&stage, &target) {
            if let Some(saved) = backup {
                rename_retry(&saved, &target).with_context(|| {
                    format!(
                        "Could not restore the previous plugin; it is kept at {}",
                        saved.display()
                    )
                })?;
            }
            return Err(error).with_context(in_use);
        }
        eprintln!("Lightroom MCP plugin installed. Quit and reopen Lightroom Classic to load it.");
        Ok(())
    })();
    if stage.exists() {
        let _ = fs::remove_dir_all(&stage);
    }
    result?;
    Ok(target)
}

pub fn prepare(paths: &Paths) -> Result<PathBuf> {
    let layout = Layout::from_env()?;
    let lock = lock_file(paths, "install.lock")?;
    lock.lock_exclusive()?;
    paths.init()?;
    paths.load()?;
    install_plugin_at(&layout, paths)
}

/// Windows cannot overwrite the image of a running process, but can rename it.
/// The renamed file is deleted by a later installation, once nothing runs from it.
fn replace_binary(staged: &Path, binary: &Path) -> Result<()> {
    let Err(error) = config::atomic_replace(staged, binary) else {
        return Ok(());
    };
    #[cfg(windows)]
    if binary.exists() {
        let retired =
            binary.with_file_name(format!("lightroom-mcp.old-{}{EXE}", uuid::Uuid::new_v4()));
        fs::rename(binary, &retired)
            .with_context(|| format!("Could not replace {} ({error})", binary.display()))?;
        if let Err(e) = fs::rename(staged, binary) {
            fs::rename(&retired, binary).with_context(|| {
                format!(
                    "Could not restore the previous executable; it is kept at {}",
                    retired.display()
                )
            })?;
            return Err(e).context("Could not install the new executable");
        }
        return Ok(());
    }
    Err(error)
}

#[cfg(windows)]
fn remove_retired(folder: &Path) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("lightroom-mcp.old-") && name.ends_with(EXE) {
            // Still fails while an older process runs from it; a later install retries.
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Install the executable at a stable path, so Downloads/npm caches can be removed.
pub fn install(paths: &Paths) -> Result<Value> {
    let layout = Layout::from_env()?;
    let source = fs::read(std::env::current_exe()?)?;
    install_at(&layout, paths, &source)
}

fn install_at(layout: &Layout, paths: &Paths, source: &[u8]) -> Result<Value> {
    let lock = lock_file(paths, "install.lock")?;
    lock.lock_exclusive()?;
    paths.init()?;
    paths.load()?;
    let plugin = install_plugin_at(layout, paths)?;
    let folder = layout.base.join("bin");
    config::private_dir(&folder)?;
    let binary = folder.join(format!("lightroom-mcp{EXE}"));
    if let Ok(meta) = fs::symlink_metadata(&binary) {
        ensure!(
            meta.is_file() && !config::is_link(&meta),
            "Refusing to replace a linked or non-file executable"
        );
    }
    #[cfg(windows)]
    remove_retired(&folder);
    if fs::read(&binary).ok().as_deref() != Some(source) {
        if binary.exists() {
            let backups = paths.root.join("binary-backups");
            config::private_dir(&backups)?;
            fs::copy(
                &binary,
                backups.join(format!("lightroom-mcp-{}{EXE}", uuid::Uuid::new_v4())),
            )?;
        }
        let staged = folder.join(format!(".binary-{}", uuid::Uuid::new_v4()));
        let result = (|| -> Result<()> {
            config::atomic_write(&staged, source)?;
            make_executable(&staged)?;
            replace_binary(&staged, &binary)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&staged);
        }
        result?;
    }
    make_executable(&binary)?;
    let client = json!({"mcpServers":{"lightroom-mcp":{"command":binary,"args":["stdio"]}}});
    let client_path = layout.base.join("mcp.json");
    config::atomic_json(&client_path, &client)?;
    Ok(
        json!({"binary":binary,"plugin":plugin,"mcp_config":client_path,
        "next":"Quit and reopen Lightroom Classic. Add the installed binary to your MCP client with argument stdio. The companion starts automatically."}),
    )
}

fn make_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(windows)]
    let _ = path; // Executability is a property of the name on Windows.
    Ok(())
}

/// Before changing an installed plugin: keep a same-version companion, replace an
/// older idle one, and refuse everything else without touching anything.
pub async fn check_running_version(paths: &Paths) -> Result<()> {
    use crate::lifecycle::{Decision, VERSION, decide};
    let Some(running) = running_version(paths).await else {
        // An unresponsive owner may still be finishing a write. Never replace its plugin.
        let path = paths.root.join("daemon.lock");
        if fs::symlink_metadata(&path).is_ok() {
            let file = config::open_private(&path, fs::OpenOptions::new().read(true).write(true))?;
            // Shared: concurrent clients making this check never block each other.
            fs2::FileExt::try_lock_shared(&file).context("A companion is running but is not responding. Finish active jobs and run `lightroom-mcp restart` before upgrading.")?;
        }
        return Ok(());
    };
    // Only an older companion is asked whether a job is running.
    let older =
        crate::lifecycle::compare_versions(&running, VERSION) == Some(std::cmp::Ordering::Less);
    let jobs = if older {
        Some(running_jobs(paths).await?)
    } else {
        None
    };
    let decision = decide(&running, VERSION, || jobs.unwrap_or(usize::MAX));
    match decision {
        Decision::Proceed => Ok(()),
        Decision::Refuse(message) => bail!(message),
        Decision::Upgrade => {
            crate::lifecycle::stop(paths).await?;
            eprintln!("Lightroom MCP updated from {running} to {VERSION}.");
            tracing::info!(from = %running, to = VERSION, "Replaced an older companion");
            Ok(())
        }
    }
}

/// The version a responsive companion reports, if one answers.
async fn running_version(paths: &Paths) -> Option<String> {
    match rpc::probe(paths, PROBE).await {
        Ok(value) if value["ok"] == true => Some(
            value["result"]["version"]
                .as_str()
                .unwrap_or("unknown")
                .to_owned(),
        ),
        _ => None,
    }
}

/// Export and other durable jobs the companion is executing right now. Queued and
/// paused jobs survive a restart, so they do not count.
async fn running_jobs(paths: &Paths) -> Result<usize> {
    let reply = rpc::query(
        paths,
        "tool",
        json!({"name":"list_jobs","arguments":{"limit":100}}),
        PROBE * 4,
    )
    .await
    .ok()
    .filter(|reply| reply["ok"] == true)
    .context("Could not ask the running Lightroom MCP companion whether an export is in progress, so it was left running. Try again shortly, or run `lightroom-mcp restart` to replace it.")?;
    Ok(reply["result"]["jobs"].as_array().map_or(0, |jobs| {
        jobs.iter().filter(|j| j["state"] == "running").count()
    }))
}

async fn ready(paths: &Paths) -> Result<bool> {
    match running_version(paths).await {
        Some(running) => {
            ensure!(
                running == crate::lifecycle::VERSION,
                "{}",
                crate::lifecycle::mismatch(&running)
            );
            Ok(true)
        }
        None => Ok(false),
    }
}

fn daemon_command(paths: &Paths, log: fs::File) -> Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .arg("daemon")
        .current_dir(&paths.root)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log);
    Ok(command)
}

#[cfg(unix)]
fn spawn_daemon(paths: &Paths, log: fs::File) -> Result<Child> {
    use std::os::unix::process::CommandExt;
    let mut command = daemon_command(paths, log)?;
    // SAFETY: setsid is async-signal-safe; the child does not use inherited MCP pipes.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    command.spawn().context("Could not start the companion")
}

/// No console window, no console shared with the client (so its Ctrl+C and
/// closing its terminal do not reach the companion), and outside the client's
/// job object where that is permitted, so the companion outlives the client.
#[cfg(windows)]
fn spawn_daemon(paths: &Paths, log: fs::File) -> Result<Child> {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
    };
    const DETACHED: u32 = CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW;
    crate::windows::stop_inheriting_stdio();
    let first = daemon_command(paths, log.try_clone()?)?
        .creation_flags(DETACHED | CREATE_BREAKAWAY_FROM_JOB)
        .spawn();
    match first {
        // A job that forbids breakaway rejects the flag with ERROR_ACCESS_DENIED.
        Err(e) if e.raw_os_error() == Some(5) => {
            daemon_command(paths, log)?.creation_flags(DETACHED).spawn()
        }
        other => other,
    }
    .context("Could not start the companion")
}

/// Multiple MCP clients share one detached daemon; none owns its job lifetime.
pub async fn ensure_daemon(paths: &Paths) -> Result<()> {
    if ready(paths).await? {
        return Ok(());
    }
    paths.check_socket()?;
    let lock = lock_file(paths, "startup.lock")?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    lock_until(&lock, deadline, "Companion startup is busy; retry shortly").await?;
    if ready(paths).await? {
        return Ok(());
    }
    let log_path = paths.root.join("daemon.log");
    let log = config::open_private(&log_path, fs::OpenOptions::new().create(true).append(true))?;
    let mut child = spawn_daemon(paths, log)?;
    loop {
        if ready(paths).await? {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            anyhow::bail!("Companion exited ({status}). See {}", log_path.display());
        }
        ensure!(
            tokio::time::Instant::now() < deadline,
            "Companion did not become ready. See {}",
            log_path.display()
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, Layout, Paths) {
        let temp = tempfile::tempdir().unwrap();
        let layout = Layout {
            modules: temp.path().join("Modules"),
            base: temp.path().join("Local").join("LightroomMCP"),
        };
        let paths = Paths {
            root: temp.path().join("state"),
        };
        paths.init().unwrap();
        (temp, layout, paths)
    }

    #[test]
    fn complete_install_is_idempotent_and_updates_preserve_previous_plugin() {
        let (_temp, layout, paths) = fixture();
        let config_before = fs::read(paths.root.join("config.json")).unwrap();
        let target = install_plugin_at(&layout, &paths).unwrap();
        assert_eq!(target, layout.plugin());
        assert!(plugin_matches(&target));
        assert!(target.join("tools.json").exists() && target.join("develop.json").exists());
        let hint: Value =
            serde_json::from_slice(&fs::read(target.join("bridge-home.json")).unwrap()).unwrap();
        assert_eq!(hint["state_directory"], json!(paths.root));
        install_plugin_at(&layout, &paths).unwrap();
        assert!(!paths.root.join("plugin-backups").exists());
        fs::write(target.join("Info.lua"), "custom version").unwrap();
        install_plugin_at(&layout, &paths).unwrap();
        assert!(plugin_matches(&target));
        let backup = fs::read_dir(paths.root.join("plugin-backups"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(
            fs::read_to_string(backup.join("Info.lua")).unwrap(),
            "custom version"
        );
        // Only the installed plugin remains beside Lightroom's other modules.
        assert_eq!(fs::read_dir(&layout.modules).unwrap().count(), 1);
        assert_eq!(
            fs::read(paths.root.join("config.json")).unwrap(),
            config_before
        );
    }

    #[test]
    fn refuses_linked_plugin_without_touching_its_destination() {
        let (temp, layout, paths) = fixture();
        fs::create_dir_all(&layout.modules).unwrap();
        let original = temp.path().join("original");
        fs::create_dir(&original).unwrap();
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&original, layout.plugin());
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_dir(&original, layout.plugin());
        if cfg!(windows) && linked.is_err() {
            return; // Creating links needs a privilege that ordinary Windows accounts lack.
        }
        linked.unwrap();
        assert!(install_plugin_at(&layout, &paths).is_err());
        assert_eq!(fs::read_dir(original).unwrap().count(), 0);
    }

    #[test]
    fn executable_install_is_idempotent_and_keeps_the_replaced_binary() {
        let (_temp, layout, paths) = fixture();
        let first = install_at(&layout, &paths, b"first build").unwrap();
        let folder = layout.base.join("bin");
        let binary = folder.join(format!("lightroom-mcp{EXE}"));
        assert_eq!(first["binary"], json!(binary));
        assert_eq!(first["plugin"], json!(layout.plugin()));
        assert_eq!(fs::read(&binary).unwrap(), b"first build");
        let client: Value =
            serde_json::from_slice(&fs::read(layout.base.join("mcp.json")).unwrap()).unwrap();
        assert_eq!(
            client,
            json!({"mcpServers":{"lightroom-mcp":{"command":binary,"args":["stdio"]}}})
        );
        assert_eq!(install_at(&layout, &paths, b"first build").unwrap(), first);
        assert!(!paths.root.join("binary-backups").exists());
        assert!(!paths.root.join("plugin-backups").exists());

        install_at(&layout, &paths, b"second build").unwrap();
        assert_eq!(fs::read(&binary).unwrap(), b"second build");
        let backup = fs::read_dir(paths.root.join("binary-backups"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(fs::read(backup).unwrap(), b"first build");
        // Neither staging files nor retired executables are left behind.
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&binary).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
    }

    #[test]
    fn refuses_to_replace_a_non_file_executable() {
        let (_temp, layout, paths) = fixture();
        let binary = layout.base.join("bin").join(format!("lightroom-mcp{EXE}"));
        fs::create_dir_all(&binary).unwrap();
        assert!(install_at(&layout, &paths, b"build").is_err());
        assert!(binary.is_dir());
    }
}
