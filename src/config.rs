use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    #[serde(default = "default_poll")]
    pub poll_ms: u64,
    #[serde(default)]
    pub allowed_roots: Vec<PathBuf>,
}
fn default_poll() -> u64 {
    50
}
#[derive(Clone)]
pub struct Paths {
    pub root: PathBuf,
}
impl Paths {
    pub fn default_home() -> Result<Self> {
        #[cfg(windows)]
        let root = PathBuf::from(std::env::var_os("APPDATA").context("APPDATA is not set")?)
            .join("LightroomMCP");
        #[cfg(unix)]
        let root = PathBuf::from(std::env::var_os("HOME").context("HOME is not set")?)
            .join(".config/lightroom-mcp");
        // A relative value would scatter private state across working directories.
        ensure!(
            root.is_absolute(),
            "The home directory variable must be an absolute path"
        );
        Ok(Self { root })
    }
    pub fn spool(&self, kind: &str) -> PathBuf {
        self.root.join("spool").join(kind)
    }
    #[cfg(unix)]
    pub fn socket(&self) -> PathBuf {
        self.root.join("daemon.sock")
    }
    /// Unix socket paths are limited (104 bytes on macOS); checked before spawning too.
    pub fn check_socket(&self) -> Result<()> {
        #[cfg(unix)]
        ensure!(
            self.socket().as_os_str().len() < 100,
            "State path is too long for a Unix socket: {}",
            self.root.display()
        );
        Ok(())
    }
    pub fn load(&self) -> Result<Config> {
        check_private(&self.root, true)?;
        let path = self.root.join("config.json");
        check_private(&path, false)?;
        let cfg: Config = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            (50..=1000).contains(&cfg.poll_ms),
            "poll_ms must be between 50 and 1000"
        );
        Ok(cfg)
    }
    pub fn init(&self) -> Result<()> {
        private_dir(&self.root)?;
        for p in [
            "requests",
            "running",
            "responses",
            "cancel",
            "native",
            "native-results",
            "native-running",
            "quarantine",
            "rpc-requests",
            "rpc-running",
            "rpc-results",
        ] {
            private_dir(&self.spool(p))?;
        }
        private_dir(&self.root.join("artifacts"))?;
        let cfg_path = self.root.join("config.json");
        if !cfg_path.exists() {
            let default = self.root.join("exports");
            private_dir(&default)?;
            let cfg = Config {
                poll_ms: default_poll(),
                allowed_roots: vec![default],
            };
            atomic_json(&cfg_path, &cfg)?;
        }
        Ok(())
    }
}
#[cfg(unix)]
pub fn private_dir(path: &Path) -> Result<()> {
    if let Ok(m) = fs::symlink_metadata(path) {
        ensure!(
            !m.file_type().is_symlink(),
            "Refusing symlink state directory"
        );
    }
    fs::create_dir_all(path)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    check_private(path, true)
}
#[cfg(unix)]
pub fn check_private(path: &Path, directory: bool) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        !m.file_type().is_symlink(),
        "Refusing symlink in private state"
    );
    // SAFETY: geteuid has no memory-safety preconditions.
    ensure!(
        m.uid() == unsafe { libc::geteuid() },
        "State is owned by another user"
    );
    ensure!(
        m.mode() & 0o077 == 0,
        "Private state must not be accessible to group/others: {}",
        path.display()
    );
    ensure!(
        if directory { m.is_dir() } else { m.is_file() },
        "Unexpected private-state file type"
    );
    Ok(())
}
#[cfg(windows)]
pub fn private_dir(path: &Path) -> Result<()> {
    crate::windows::private_dir(path)
}
#[cfg(windows)]
pub fn check_private(path: &Path, directory: bool) -> Result<()> {
    crate::windows::check_private(path, directory)
}
/// Open a regular file in private state without following a link at its final component.
/// New Unix files are owner-only; new Windows files inherit the protected directory DACL.
pub fn open_private(path: &Path, options: &mut OpenOptions) -> Result<fs::File> {
    #[cfg(unix)]
    options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT opens a link itself, so check_private can refuse it.
        options.custom_flags(0x0020_0000);
    }
    let file = options
        .open(path)
        .with_context(|| format!("Cannot open {}", path.display()))?;
    check_private(path, false)?;
    Ok(file)
}
/// Reparse points include Windows junctions, not only symbolic links.
pub fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(unix)]
    {
        metadata.file_type().is_symlink()
    }
}
/// Replace on the same filesystem without a delete-then-rename window.
pub fn atomic_replace(from: &Path, to: &Path) -> Result<()> {
    replace(from, to, true)
}
fn replace(from: &Path, to: &Path, durable: bool) -> Result<()> {
    #[cfg(windows)]
    {
        crate::windows::replace(from, to, durable)
    }
    #[cfg(unix)]
    {
        fs::rename(from, to)?;
        if durable {
            fs::File::open(to.parent().context("No parent")?)?.sync_all()?;
        }
        Ok(())
    }
}
/// Durable: survives power loss once this returns. Use for state that recovery reads.
pub fn atomic_json(path: &Path, value: &impl Serialize) -> Result<()> {
    atomic_write(path, &serde_json::to_vec(value)?)
}
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<()> {
    write_file(path, bytes, true)
}
/// Atomic but not durable: readers never see a partial file, yet a power failure may
/// lose it (no fsync of file or directory). Only for files whose loss is harmless or
/// already handled, e.g. caches and requests not yet claimed by Lightroom.
pub fn ephemeral_json(path: &Path, value: &impl Serialize) -> Result<()> {
    ephemeral_write(path, &serde_json::to_vec(value)?)
}
pub fn ephemeral_write(path: &Path, bytes: &[u8]) -> Result<()> {
    write_file(path, bytes, false)
}
fn write_file(path: &Path, bytes: &[u8], durable: bool) -> Result<()> {
    let parent = path.parent().context("Path has no parent")?;
    let tmp = parent.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| -> Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut f = options.open(&tmp)?;
        f.write_all(bytes)?;
        if durable {
            f.sync_all()?;
        }
        drop(f); // Windows cannot replace an open file without appropriate sharing flags.
        replace(&tmp, path, durable)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
/// Canonicalize existing ancestors, reject traversal/control characters and restrict to configured roots.
/// This is a same-user boundary, not protection against malicious software running as the same user.
pub fn authorized_path(raw: &str, roots: &[PathBuf]) -> Result<PathBuf> {
    ensure!(
        !raw.chars().any(char::is_control),
        "Path contains control characters"
    );
    let p = PathBuf::from(raw);
    #[cfg(windows)]
    crate::windows::validate_external_path(&p)?;
    ensure!(
        p.is_absolute(),
        "Use an absolute path (not ~ or a relative path)"
    );
    ensure!(
        !p.components().any(|c| matches!(c, Component::ParentDir)),
        "Path traversal is not allowed"
    );
    let mut ancestor = p.as_path();
    let mut tail = Vec::new();
    while !ancestor.exists() {
        // Broken symlinks must not be treated as nonexistent paths.
        ensure!(
            fs::symlink_metadata(ancestor).is_err(),
            "Refusing unresolved symlink"
        );
        tail.push(ancestor.file_name().context("Invalid path")?.to_owned());
        ancestor = ancestor.parent().context("No existing ancestor")?;
    }
    let mut canonical = ancestor.canonicalize()?;
    for part in tail.into_iter().rev() {
        canonical.push(part);
    }
    for root in roots {
        if let Ok(root) = root.canonicalize()
            && canonical.starts_with(root)
        {
            return sdk_path(canonical);
        }
    }
    bail!(
        "Path is outside allowed_roots. Add the folder locally to config.json, then restart the daemon."
    )
}
/// Strip only canonical Windows disk/UNC verbatim prefixes for the Lightroom SDK.
pub fn sdk_path(path: PathBuf) -> Result<PathBuf> {
    #[cfg(windows)]
    {
        let s = path.to_str().context("Path is not Unicode")?;
        if let Some(tail) = s.strip_prefix(r"\\?\UNC\") {
            return Ok(PathBuf::from(format!(r"\\{}", tail)));
        }
        if let Some(tail) = s.strip_prefix(r"\\?\") {
            ensure!(
                tail.as_bytes().get(1) == Some(&b':'),
                "Unsupported Windows device path"
            );
            return Ok(PathBuf::from(tail));
        }
    }
    Ok(path)
}
/// Lua files inherit the protected state directory. Other-user access is denied;
/// this is not a sandbox against malicious code running as the same user.
pub fn check_mailbox_file(path: &Path, root: &Path) -> Result<()> {
    check_private(root, true)?;
    let m = fs::symlink_metadata(path)?;
    ensure!(m.is_file() && !is_link(&m), "Not a regular mailbox file");
    #[cfg(unix)]
    ensure!(
        m.uid() == unsafe { libc::geteuid() },
        "Foreign-owned mailbox file"
    );
    #[cfg(windows)]
    crate::windows::check_private(path, false)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_traversal_and_sibling_prefix() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().join("allowed");
        fs::create_dir(&root).unwrap();
        assert!(
            authorized_path(
                &format!("{}/../secret", root.display()),
                std::slice::from_ref(&root)
            )
            .is_err()
        );
        assert!(
            authorized_path(
                &format!("{}-other/x", root.display()),
                std::slice::from_ref(&root)
            )
            .is_err()
        );
        assert!(authorized_path(&format!("{}/new/x.jpg", root.display()), &[root]).is_ok());
    }
    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escape() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a");
        let b = d.path().join("b");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        std::os::unix::fs::symlink(&b, a.join("escape")).unwrap();
        assert!(
            authorized_path(
                a.join("escape/x").to_str().unwrap(),
                std::slice::from_ref(&a)
            )
            .is_err()
        );
    }
}
