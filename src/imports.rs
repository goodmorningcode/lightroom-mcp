//! Bounded recursive preflight. Only the companion can send a file manifest to Lua.
use crate::config::{authorized_path, is_link};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};
const MAX_FILES: usize = 1000;
const MAX_ENTRIES: usize = 100_000;
const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "tif", "tiff", "dng", "cr2", "cr3", "nef", "nrw", "arw", "raf", "rw2",
    "orf", "pef", "srw", "heic", "heif", "psd",
];
fn text(path: &Path) -> Result<&str> {
    path.to_str().context("Import path is not Unicode")
}
fn supported(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| EXTENSIONS.contains(&s.to_ascii_lowercase().as_str()))
}
fn regular(path: &Path) -> Result<fs::Metadata> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        !is_link(&m),
        "IMPORT_LINK_REJECTED: symlinks and junctions are not followed: {}",
        path.display()
    );
    ensure!(
        m.is_file() || m.is_dir(),
        "IMPORT_SPECIAL_FILE: {}",
        path.display()
    );
    Ok(m)
}
pub fn plan(args: &Value, roots: &[PathBuf]) -> Result<Value> {
    let requested = Path::new(
        args["source_path"]
            .as_str()
            .context("source_path required")?,
    );
    regular(requested)?;
    let source = authorized_path(text(requested)?, roots)?;
    let source_meta = regular(&source)?;
    let recursive = args["recursive"].as_bool().unwrap_or(true);
    let copy_to = args
        .get("copy_to")
        .and_then(Value::as_str)
        .map(|p| authorized_path(p, roots))
        .transpose()?;
    if let Some(copy) = &copy_to {
        ensure!(
            !copy.exists() || regular(copy)?.is_dir(),
            "copy_to must be a folder"
        );
        ensure!(
            !source_meta.is_dir() || !copy.starts_with(&source),
            "COPY_INSIDE_SOURCE: choose a destination outside the imported tree"
        );
    }
    let mut files = Vec::new();
    let mut stack = vec![source.clone()];
    let mut scanned = 1;
    while let Some(path) = stack.pop() {
        let m = regular(&path)?;
        authorized_path(text(&path)?, roots)?;
        if m.is_dir() {
            let mut entries = Vec::new();
            for entry in fs::read_dir(&path)? {
                scanned += 1;
                ensure!(
                    scanned <= MAX_ENTRIES,
                    "IMPORT_TOO_LARGE: narrow the source folder"
                );
                let child = entry?.path();
                let cm = regular(&child)?;
                // Inspect links even in nonrecursive mode, but skip nested directories.
                if cm.is_file() || recursive {
                    entries.push(child);
                }
            }
            entries.sort();
            stack.extend(entries.into_iter().rev());
        } else if supported(&path) {
            files.push(path);
            ensure!(
                files.len() <= MAX_FILES,
                "IMPORT_TOO_LARGE: import at most 1000 photographs per operation"
            );
        }
    }
    ensure!(
        !files.is_empty(),
        "NO_SUPPORTED_PHOTOS: no supported images found"
    );
    files.sort();
    let mut seen = HashSet::new();
    let mut manifest = Vec::new();
    for file in files {
        let target = if let Some(copy) = &copy_to {
            let relative = if source_meta.is_dir() {
                file.strip_prefix(&source)?
            } else {
                Path::new(file.file_name().context("No filename")?)
            };
            authorized_path(text(&copy.join(relative))?, roots)?
        } else {
            file.clone()
        };
        let key = if cfg!(windows) {
            text(&target)?.to_lowercase()
        } else {
            text(&target)?.to_owned()
        };
        ensure!(
            seen.insert(key),
            "DUPLICATE_DESTINATION: {}",
            target.display()
        );
        if copy_to.is_some() {
            ensure!(
                fs::symlink_metadata(&target).is_err(),
                "FILE_EXISTS: import never overwrites {}",
                target.display()
            );
        }
        manifest.push(json!({"source":file,"target":target}));
    }
    let mut plan = json!({"catalog_id":args["catalog_id"],"recursive":recursive,"files":manifest});
    if let Some(c) = args.get("collection_name") {
        plan["collection_name"] = c.clone();
    }
    Ok(plan)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let s = d.path().join("source");
        let t = d.path().join("copy");
        fs::create_dir_all(s.join("a")).unwrap();
        fs::create_dir_all(s.join("b")).unwrap();
        fs::write(s.join("root.jpg"), b"x").unwrap();
        fs::write(s.join("a/same.DNG"), b"x").unwrap();
        fs::write(s.join("b/same.DNG"), b"x").unwrap();
        fs::write(s.join("note.xmp"), b"x").unwrap();
        (d, s, t)
    }
    #[test]
    fn recursive_default_preserves_structure() {
        let (d, s, t) = setup();
        let p = plan(
            &json!({"catalog_id":"c","source_path":s,"copy_to":t}),
            &[d.path().to_owned()],
        )
        .unwrap();
        let files = p["files"].as_array().unwrap();
        assert_eq!(files.len(), 3);
        assert!(
            files
                .iter()
                .any(|i| Path::new(i["target"].as_str().unwrap()).ends_with("a/same.DNG"))
        );
    }
    #[test]
    fn shallow_opt_out() {
        let (d, s, _) = setup();
        let p = plan(
            &json!({"catalog_id":"c","source_path":s,"recursive":false}),
            &[d.path().to_owned()],
        )
        .unwrap();
        assert_eq!(p["files"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn conflicts_preflight_before_copy() {
        let (d, s, t) = setup();
        fs::create_dir_all(t.join("a")).unwrap();
        fs::write(t.join("a/same.DNG"), b"old").unwrap();
        assert!(
            plan(
                &json!({"catalog_id":"c","source_path":s,"copy_to":t}),
                &[d.path().to_owned()]
            )
            .is_err()
        );
        assert!(!t.join("root.jpg").exists());
    }
    #[test]
    fn source_and_copy_roots_enforced() {
        let (d, s, t) = setup();
        assert!(
            plan(
                &json!({"catalog_id":"c","source_path":s,"copy_to":t}),
                std::slice::from_ref(&s)
            )
            .is_err()
        );
        assert!(plan(&json!({"catalog_id":"c","source_path":d.path()}), &[s]).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn nested_symlink_rejected() {
        let (d, s, _) = setup();
        std::os::unix::fs::symlink(d.path(), s.join("a/escape")).unwrap();
        assert!(
            plan(
                &json!({"catalog_id":"c","source_path":s}),
                &[d.path().to_owned()]
            )
            .is_err()
        );
    }
    #[test]
    fn copying_into_source_is_rejected() {
        let (d, s, _) = setup();
        assert!(
            plan(
                &json!({"catalog_id":"c","source_path":s,"copy_to":s.join("copy")}),
                &[d.path().to_owned()]
            )
            .is_err()
        );
    }
    #[test]
    fn recursive_preflight_is_bounded() {
        let d = tempfile::tempdir().unwrap();
        for n in 0..1001 {
            fs::write(d.path().join(format!("{n}.jpg")), b"x").unwrap();
        }
        assert!(
            plan(
                &json!({"catalog_id":"c","source_path":d.path()}),
                &[d.path().to_owned()]
            )
            .is_err()
        );
    }
}
