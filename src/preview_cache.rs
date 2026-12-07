//! Opportunistic, read-only adapter for Lightroom's private version-13 preview
//! index. Cache/SDK candidates race without export rendering; freshness is unverified.
use crate::jobs::Jobs;
use anyhow::{Context, Result, ensure};
use image::{
    DynamicImage, ImageDecoder, ImageEncoder, Limits, RgbImage,
    codecs::jpeg::{JpegDecoder, JpegEncoder},
    metadata::Orientation,
};
use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::{Duration, Instant, UNIX_EPOCH},
};

const MAX_JPEG: u64 = 3_500_000;
fn slots() -> &'static Arc<tokio::sync::Semaphore> {
    static S: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    S.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(2)))
}
/// Lightroom's local photo ID: a photo_ref is the decimal ID (`<catalog_id>:` is accepted).
pub fn local_id(reference: &Value) -> Option<i64> {
    let text = reference.as_str()?;
    let id = text.rsplit(':').next()?;
    (!id.is_empty()
        && !id.starts_with('0')
        && id.len() <= 15
        && id.bytes().all(|b| b.is_ascii_digit()))
    .then(|| id.parse().ok())
    .flatten()
}
pub struct CachedPreview {
    pub result: Value,
    pub jpeg: Vec<u8>,
}

pub async fn preview(jobs: &Jobs, args: Value) -> Result<Value> {
    let detail = args["detail"] == true;
    let mut result = race_call(jobs, "get_photo_preview", args, 90).await?;
    trim(&mut result, detail);
    Ok(result)
}
/// Timing and cache diagnostics only matter when a preview failed.
const DIAGNOSTICS: &[&str] = &[
    "last_edit_time",
    "cache",
    "timings_ms",
    "thumbnail_attempts",
    "bytes",
    "sdk_dimensions",
    "sdk_bytes",
    "request_age_seconds",
    "fallback_reason",
];
/// Public preview or contact-sheet cell: reference, filename, size and source;
/// diagnostics only for a failure or with detail=true.
pub(crate) fn trim(v: &mut Value, detail: bool) {
    if detail || v["status"] == "failed" {
        return;
    }
    if let Some(map) = v.as_object_mut() {
        for key in DIAGNOSTICS {
            map.remove(*key);
        }
    }
}

/// A private, per-operation mailbox lets Lua consume cache pixels without
/// issuing another SDK call while its original thumbnail request is pending.
/// The watcher never mutates Lightroom's preview files or catalog database.
pub async fn race_call(jobs: &Jobs, action: &str, args: Value, seconds: u64) -> Result<Value> {
    race_call_id(
        jobs,
        &uuid::Uuid::new_v4().to_string(),
        action,
        args,
        seconds,
    )
    .await
}
pub async fn race_call_id(
    jobs: &Jobs,
    id: &str,
    action: &str,
    args: Value,
    seconds: u64,
) -> Result<Value> {
    ensure!(
        args["mode"] != "fresh" && args["preview_mode"] != "fresh",
        "FRESH_PREVIEW_UNAVAILABLE: previews no longer export/render; use auto (cache/SDK freshness is unverified)"
    );
    let refs = args["photo_refs"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| vec![args["photo_id"].clone()]);
    let size = args["size"].as_u64().unwrap_or(512).min(2000) as u32;
    ensure!(
        refs.len() <= 36 && (64..=2000).contains(&size),
        "Invalid cache request"
    );
    // Resolve selectors once through the SDK. The pixel operation rechecks the
    // active catalog and each candidate's edit time before consuming its bytes.
    let info = jobs
        .bridge
        .call(
            "_preview_cache_info",
            json!({"catalog_id":args["catalog_id"],"photo_refs":refs}),
        )
        .await?;
    ensure!(
        info["catalog_id"] == args["catalog_id"]
            && info["cells"]
                .as_array()
                .is_some_and(|c| c.len() == refs.len()),
        "Invalid cache race identity"
    );
    ensure!(uuid::Uuid::parse_str(id).is_ok(), "Invalid cache race ID");
    let root = jobs.paths.root.join("artifacts/preview-races");
    crate::config::private_dir(&root)?;
    // Orphans from a stopped daemon contain only expendable normalized JPEGs.
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        let meta = fs::symlink_metadata(entry.path())?;
        if uuid::Uuid::parse_str(&entry.file_name().to_string_lossy()).is_ok()
            && meta.is_dir()
            && !crate::config::is_link(&meta)
            && meta.modified()?.elapsed().unwrap_or_default() > Duration::from_secs(86400)
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
    let folder = root.join(id);
    crate::config::private_dir(&folder)?;
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(folder.clone());
    // Fill ready filesystem candidates before Lua asks the SDK for any pixels.
    let empty = vec![false; refs.len()];
    if let Some(frames) = read_candidates(info.clone(), jobs.paths.root.clone(), empty, size).await
    {
        publish_candidates(&info, &folder, frames);
    }
    let watcher = watch(
        info,
        jobs.paths.root.clone(),
        folder,
        size,
        Duration::from_millis(250),
    );
    tokio::pin!(watcher);
    // Dropping a watcher may leave a blocking read finishing, but that worker
    // only returns bytes. Publication stays on this cancellable async future.
    tokio::select! {
        result=jobs.bridge.call_id(id,action,args,seconds)=>result,
        _=&mut watcher=>unreachable!("cache watcher waits until its owner completes"),
    }
}
async fn read_candidates(
    info: Value,
    state_root: PathBuf,
    done: Vec<bool>,
    size: u32,
) -> Option<Vec<Option<CachedPreview>>> {
    let permit = slots().clone().try_acquire_owned().ok()?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let mut cache = Cache::open(Path::new(info["catalog_path"].as_str()?)).ok();
        Some(
            info["cells"]
                .as_array()?
                .iter()
                .enumerate()
                .map(|(i, cell)| {
                    if done[i] || !cell["last_edit_time"].is_number() {
                        return None;
                    }
                    // SDK pixels can lag the observed edit time. Give Lightroom's
                    // own cache a chance to catch up before reusing those pixels.
                    cache
                        .as_mut()
                        .and_then(|c| c.read(cell, size).ok())
                        .or_else(|| {
                            crate::thumbnail::load(
                                &state_root,
                                &info["catalog_id"],
                                &cell["photo_ref"],
                                &cell["last_edit_time"],
                                size,
                            )
                        })
                })
                .collect::<Vec<_>>(),
        )
    })
    .await
    .ok()
    .flatten()
}
fn publish_candidates(info: &Value, folder: &Path, frames: Vec<Option<CachedPreview>>) {
    for (i, frame) in frames.into_iter().enumerate() {
        if let Some(mut frame) = frame {
            frame.result["last_edit_time"] = info["cells"][i]["last_edit_time"].clone();
            // Metadata is the publication marker. Failed writes remain misses.
            let _ = (|| -> Result<()> {
                // Cache only: a lost or empty frame fails JPEG validation and is a miss.
                crate::config::ephemeral_write(
                    &folder.join(format!("{}.jpg", i + 1)),
                    &frame.jpeg,
                )?;
                crate::config::ephemeral_json(
                    &folder.join(format!("{}.json", i + 1)),
                    &frame.result,
                )
            })();
        }
    }
}
async fn watch(info: Value, state_root: PathBuf, folder: PathBuf, size: u32, interval: Duration) {
    let count = info["cells"].as_array().map_or(0, Vec::len);
    // The native operation owns the lifetime, including queued later cells.
    loop {
        let done = (0..count)
            .map(|i| folder.join(format!("{}.json", i + 1)).exists())
            .collect::<Vec<_>>();
        if done.iter().all(|v| *v) {
            break;
        }
        tokio::time::sleep(interval).await;
        if let Some(frames) = read_candidates(info.clone(), state_root.clone(), done, size).await {
            publish_candidates(&info, &folder, frames);
        }
    }
    std::future::pending::<()>().await
}

async fn connected_catalog(jobs: &Jobs) -> Result<Value> {
    let id = uuid::Uuid::new_v4().to_string();
    let status = jobs
        .bridge
        .call_id(&id, "lightroom_status", json!({}), 10)
        .await
        .map_err(|e| {
            if e.to_string().starts_with(crate::bridge::NOT_CONNECTED) {
                return e;
            }
            anyhow::anyhow!(
                "LIGHTROOM_NOT_CONNECTED: Lightroom did not answer within 10 seconds ({e})"
            )
        })?;
    let catalog = status["catalog_id"].clone();
    ensure!(
        catalog.is_string(),
        "NO_CATALOG: Open a Lightroom Classic catalog"
    );
    Ok(catalog)
}

/// `bench-previews --after-edit`: phase "info" only describes the active photo.
/// Phases "A" (no request) and "B" (one 512 px request) let Lua nudge and then
/// restore Exposure2012 while this polls the preview cache every 50 ms.
pub async fn after_edit(jobs: &Jobs, phase: &str) -> Result<Value> {
    static RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    use std::sync::atomic::Ordering;
    ensure!(
        matches!(phase, "info" | "A" | "B"),
        "INVALID_ARGUMENT: phase must be info, A or B"
    );
    let catalog = connected_catalog(jobs).await?;
    let info_args = json!({"catalog_id":catalog,"phase":"info"});
    if phase == "info" {
        return jobs.bridge.call("_benchmark_after_edit", info_args).await;
    }
    ensure!(
        !RUNNING.swap(true, Ordering::SeqCst),
        "BENCHMARK_BUSY: Another after-edit phase is already running"
    );
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _release = Release;
    let info = jobs.bridge.call("_benchmark_after_edit", info_args).await?;
    let photo = local_id(&info["photo_ref"]).context("Invalid photo reference")?;
    let wait: u64 = if phase == "A" { 10 } else { 30 };
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let catalog_path = PathBuf::from(info["catalog_path"].as_str().unwrap_or(""));
    let poll_stop = stop.clone();
    let poller = tokio::task::spawn_blocking(move || -> (Option<String>, Vec<Value>) {
        let cache = match Cache::open(&catalog_path) {
            Ok(c) => c,
            Err(e) => return (Some(e.to_string()), Vec::new()),
        };
        let started = Instant::now();
        let (mut seen, mut changes) = (Value::Null, Vec::new());
        // Bounded even if the Lua call is lost; normally stopped when it returns.
        while !poll_stop.load(Ordering::SeqCst) && started.elapsed().as_secs() < wait + 90 {
            let levels = cache.probe(photo).map_or_else(
                |e| json!({"error":e.to_string()}),
                |l| {
                    json!(
                        l.iter()
                            .map(|(e, w, h, m)| json!({"edge":e,"width":w,"height":h,"modified":m}))
                            .collect::<Vec<_>>()
                    )
                },
            );
            if levels != seen {
                let now = std::time::SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0.0, |d| d.as_secs_f64());
                changes.push(json!({"unix":now,"levels":levels}));
                seen = levels;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        (None, changes)
    });
    let outcome = jobs
        .bridge
        .call_id(
            &uuid::Uuid::new_v4().to_string(),
            "_benchmark_after_edit",
            json!({"catalog_id":catalog,"phase":phase,"wait_seconds":wait}),
            wait + 60,
        )
        .await;
    stop.store(true, Ordering::SeqCst);
    let (index_error, changes) = poller.await?;
    let mut result = outcome?;
    let fresh = fresh_level(&result, &changes, wait as f64);
    result["cache"] =
        json!({"wait_seconds":wait,"index_error":index_error,"fresh":fresh,"observations":changes});
    Ok(result)
}

/// First observed cache level whose file is not older than the edit (the
/// staleness rule of `Cache::read`), within `wait` seconds of the write.
pub fn fresh_level(result: &Value, changes: &[Value], wait: f64) -> Value {
    const EPOCH_2001: f64 = 978307200.0;
    let Some(write) = result["write_returned"].as_f64().map(|t| t + EPOCH_2001) else {
        return Value::Null;
    };
    let edit = result["last_edit_after"]
        .as_f64()
        .map_or(write, |t| t + EPOCH_2001);
    for change in changes {
        let at = change["unix"].as_f64().unwrap_or(0.0);
        if at - write > wait {
            break;
        }
        let hit = change["levels"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|l| l["modified"].as_f64().is_some_and(|m| m >= edit));
        if let Some(level) = hit {
            return json!({"ms":((at - write) * 1000.0).max(0.0),"edge":level["edge"],"width":level["width"],"height":level["height"]});
        }
    }
    Value::Null
}

/// Diagnostic for `lightroom-mcp bench-previews`: Lua times the SDK route on
/// its own, then each cache read is timed here with no race. Read-only.
pub async fn benchmark(jobs: &Jobs, limit: u64, edges: Vec<u64>) -> Result<Value> {
    let catalog = connected_catalog(jobs).await?;
    let seconds = (limit * edges.len() as u64 * 17 + 60).min(1700);
    let mut result = jobs
        .bridge
        .call_id(
            &uuid::Uuid::new_v4().to_string(),
            "_benchmark_previews",
            json!({"catalog_id":catalog,"limit":limit,"edges":edges}),
            seconds,
        )
        .await?;
    let input = result.clone();
    let rows = tokio::task::spawn_blocking(move || -> Vec<Value> {
        let path = Path::new(input["catalog_path"].as_str().unwrap_or(""));
        let opened = Instant::now();
        let mut cache = Cache::open(path).map_err(|e| e.to_string());
        let open_ms = opened.elapsed().as_secs_f64() * 1000.0;
        let photos = input["photos"].as_array().cloned().unwrap_or_default();
        photos
            .iter()
            .map(|photo| {
                let cell = json!({"photo_ref":photo["photo_ref"],"last_edit_time":photo["last_edit_time"]});
                let reads = edges
                    .iter()
                    .map(|&edge| {
                        let started = Instant::now();
                        let read = match cache.as_mut() {
                            Ok(c) => c.read(&cell, edge as u32).map_err(|e| e.to_string()),
                            Err(e) => Err(e.clone()),
                        };
                        let ms = started.elapsed().as_secs_f64() * 1000.0;
                        match read {
                            Ok(hit) => {
                                let level = &hit.result["cache"];
                                json!({"requested_edge":edge,"hit":true,"ms":ms,
                                    "level_width":level["input_width"],"level_height":level["input_height"],"level_bytes":level["input_bytes"],
                                    "width":hit.result["width"],"height":hit.result["height"],"bytes":hit.result["bytes"]})
                            }
                            Err(e) => json!({"requested_edge":edge,"hit":false,"ms":ms,"error":e}),
                        }
                    })
                    .collect::<Vec<_>>();
                json!({"index_open_ms":open_ms,"reads":reads})
            })
            .collect()
    })
    .await?;
    for (photo, cache) in result["photos"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .zip(rows)
    {
        photo["cache"] = cache;
    }
    Ok(result)
}

#[derive(Debug, PartialEq)]
struct Entry {
    uuid: String,
    digest: String,
    orientation: String,
}
struct Cache {
    root: PathBuf,
    db: Connection,
}
impl Cache {
    fn open(catalog: &Path) -> Result<Self> {
        ensure!(
            catalog.is_absolute() && catalog.extension().is_some_and(|s| s == "lrcat"),
            "Invalid catalog path"
        );
        let stem = catalog
            .file_stem()
            .context("Missing catalog name")?
            .to_str()
            .context("Invalid catalog name")?;
        let root = catalog
            .with_file_name(format!("{stem} Previews.lrdata"))
            .canonicalize()?;
        let file = root.join("previews.db");
        let meta = fs::symlink_metadata(&file)?;
        ensure!(
            meta.is_file() && !crate::config::is_link(&meta) && meta.len() <= 256 * 1024 * 1024,
            "Unsupported cache index"
        );
        let db = Connection::open_with_flags(
            file,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.busy_timeout(Duration::from_millis(20))?;
        db.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_LENGTH, 1024 * 1024)?;
        db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
        let version: f64 = db.query_row("SELECT version FROM StoreInfo", [], |r| r.get(0))?;
        ensure!(version == 13.0, "Unsupported preview cache schema");
        Ok(Self { root, db })
    }
    /// Index lookup and file stat only: (edge, width, height, modified unix seconds) per level.
    fn probe(&self, id: i64) -> Result<Vec<(u32, u32, u32, f64)>> {
        let entry = self.entry(id)?;
        ensure!(
            entry.uuid.len() == 36
                && uuid::Uuid::parse_str(&entry.uuid).is_ok()
                && entry.digest.len() == 32
                && entry.digest.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid cache identity"
        );
        let mut statement = self.db.prepare(
            "SELECT CAST(longDimension AS INTEGER),CAST(width AS INTEGER),CAST(height AS INTEGER) FROM PyramidLevel WHERE uuid=? AND digest=? AND longDimension<=16384 ORDER BY longDimension",
        )?;
        let levels = statement
            .query_map(rusqlite::params![entry.uuid, entry.digest], |r| {
                Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, u32>(1)?,
                    r.get::<_, u32>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(levels
            .into_iter()
            .filter_map(|(edge, width, height)| {
                let path = self
                    .root
                    .join(&entry.uuid[..1])
                    .join(&entry.uuid[..4])
                    .join(format!("{}-{}_{}", entry.uuid, entry.digest, edge))
                    .canonicalize()
                    .ok()?;
                if !path.starts_with(&self.root) {
                    return None;
                }
                let modified = fs::metadata(path).ok()?.modified().ok()?;
                Some((
                    edge,
                    width,
                    height,
                    modified.duration_since(UNIX_EPOCH).ok()?.as_secs_f64(),
                ))
            })
            .collect())
    }
    fn entry(&self, id: i64) -> Result<Entry> {
        Ok(self.db.query_row(
            "SELECT uuid,digest,orientation FROM ImageCacheEntry WHERE imageId=?",
            [id],
            |r| {
                Ok(Entry {
                    uuid: r.get(0)?,
                    digest: r.get(1)?,
                    orientation: r.get(2)?,
                })
            },
        )?)
    }
    fn read(&mut self, cell: &Value, size: u32) -> Result<CachedPreview> {
        let started = Instant::now();
        let reference = cell["photo_ref"].as_str().context("Unresolved photo")?;
        let id = local_id(&cell["photo_ref"]).context("Invalid photo reference")?;
        let entry = self.entry(id)?;
        ensure!(
            entry.uuid.len() == 36
                && uuid::Uuid::parse_str(&entry.uuid).is_ok()
                && entry.digest.len() == 32
                && entry.digest.bytes().all(|b| b.is_ascii_hexdigit()),
            "Invalid cache identity"
        );
        let (edge,width,height):(u32,u32,u32)=self.db.query_row(
            "SELECT CAST(longDimension AS INTEGER),CAST(width AS INTEGER),CAST(height AS INTEGER) FROM PyramidLevel WHERE uuid=? AND digest=? AND longDimension>=? AND longDimension<=16384 ORDER BY longDimension LIMIT 1",
            rusqlite::params![entry.uuid,entry.digest,size],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        ensure!(
            width > 0
                && height > 0
                && width <= 16384
                && height <= 16384
                && u64::from(width) * u64::from(height) <= crate::thumbnail::MAX_PIXELS,
            "Invalid cache dimensions"
        );
        let path = self
            .root
            .join(&entry.uuid[..1])
            .join(&entry.uuid[..4])
            .join(format!("{}-{}_{}", entry.uuid, entry.digest, edge));
        // Reject symlink escapes even if an index or cache file is malformed.
        let canonical = path.canonicalize()?;
        ensure!(
            canonical.starts_with(&self.root),
            "Cache path escaped its root"
        );
        let before = fs::metadata(&canonical)?;
        ensure!(
            before.is_file() && before.len() <= crate::thumbnail::MAX_INPUT,
            "Cache JPEG exceeds limits"
        );
        // Reject stale files before decoding, especially while polling large levels.
        let last_edit = cell["last_edit_time"].as_f64();
        let modified = before.modified()?.duration_since(UNIX_EPOCH)?.as_secs_f64();
        ensure!(
            last_edit.is_none_or(|t| modified >= t + 978307200.0),
            "Cache predates the observed edit"
        );
        let mut bytes = Vec::new();
        fs::File::open(&canonical)?
            .take(crate::thumbnail::MAX_INPUT + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == before.len() && bytes.len() as u64 <= crate::thumbnail::MAX_INPUT,
            "Cache file changed"
        );
        let mut decoder = JpegDecoder::new(Cursor::new(&bytes))?;
        ensure!(
            decoder.dimensions() == (width, height),
            "Cache dimensions disagree"
        );
        let mut limits = Limits::default();
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        limits.max_alloc = Some(384 * 1024 * 1024);
        limits.reserve(decoder.total_bytes())?;
        decoder.set_limits(limits)?;
        let icc = decoder
            .icc_profile()?
            .context("Cache image has no colour profile")?;
        ensure!(icc.len() <= 64 * 1024, "Unsupported cache colour profile");
        let profile = ColorProfile::new_from_slice(&icc)?;
        ensure!(
            profile.color_space == DataColorSpace::Rgb,
            "Unsupported cache colour space"
        );
        let mut image = DynamicImage::ImageRgb8(DynamicImage::from_decoder(decoder)?.to_rgb8());
        // Cache JPEGs observed here omit EXIF orientation. Index orientation
        // describes their stored pixels; do not apply original-file EXIF twice.
        image.apply_orientation(orientation(&entry.orientation)?);
        if image.width().max(image.height()) > size {
            image = image.resize(size, size, image::imageops::FilterType::Triangle);
        }
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, 90);
        encoder.set_icc_profile(icc)?;
        encoder.encode_image(&image)?;
        ensure!(
            jpeg.len() as u64 <= MAX_JPEG,
            "Normalized cache image exceeds limits"
        );
        let after = fs::metadata(&canonical)?;
        ensure!(
            before.len() == after.len()
                && before.modified()? == after.modified()?
                && self.entry(id)? == entry,
            "Cache changed during read"
        );
        let modified = after.modified()?.duration_since(UNIX_EPOCH)?.as_secs_f64();
        // Lightroom dates are seconds since 2001. This is a diagnostic heuristic,
        // never sufficient to promote a cached frame to verified freshness.
        let last_edit = cell["last_edit_time"].as_f64();
        // An older file is positive evidence against readiness. A newer file is
        // only a hint, so the success below remains explicitly unverified.
        ensure!(
            last_edit.is_none_or(|t| modified >= t + 978307200.0),
            "Cache predates the observed edit"
        );
        let cache = json!({"digest":entry.digest,"modified_unix_seconds":modified,"last_edit_time_lightroom":last_edit,
            "modified_after_last_edit":last_edit.map(|t|modified>=t+978307200.0),"orientation":entry.orientation,"input_width":width,"input_height":height,
            "input_bytes":bytes.len(),"color_profile":"preserved","color_conversion":false,"read_normalize_ms":started.elapsed().as_secs_f64()*1000.0});
        Ok(CachedPreview {
            result: json!({"photo_ref":reference,"width":image.width(),"height":image.height(),"bytes":jpeg.len(),
            "source":"cache","freshness":"unverified","cache":cache}),
            jpeg,
        })
    }
}
fn orientation(value: &str) -> Result<Orientation> {
    let exif = match value {
        "AB" => 1,
        "BA" => 2,
        "CD" => 3,
        "DC" => 4,
        "CB" => 5,
        "BC" => 6,
        "AD" => 7,
        "DA" => 8,
        _ => anyhow::bail!("Unknown cache orientation"),
    };
    Ok(Orientation::from_exif(exif).expect("valid EXIF constant"))
}
pub(crate) fn to_srgb(rgb: &RgbImage, profile: &ColorProfile) -> Result<RgbImage> {
    let transform = profile.create_transform_8bit(
        Layout::Rgb,
        &ColorProfile::new_srgb(),
        Layout::Rgb,
        TransformOptions::default(),
    )?;
    let mut result = RgbImage::new(rgb.width(), rgb.height());
    transform.transform(rgb.as_raw(), result.as_mut())?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine, engine::general_purpose::STANDARD};
    const UUID: &str = "17AB942F-5B31-458C-99F9-0372C58E0E35";
    const DIGEST: &str = "2eff712b8b00042e76da79f38bc6fd50";
    #[tokio::test]
    async fn preview_and_sheet_each_resolve_cache_identity_only_once() {
        let temp = tempfile::tempdir().unwrap();
        let paths = crate::config::Paths {
            root: temp.path().join("state"),
        };
        paths.init().unwrap();
        let jobs = Jobs {
            store: crate::store::Store::new(paths.root.join("test.sqlite")).unwrap(),
            bridge: crate::bridge::Bridge::new(paths.clone(), 5),
            config: paths.load().unwrap(),
            paths: paths.clone(),
        };
        let p = paths.clone();
        let responder = tokio::spawn(async move {
            let mut seen = std::collections::BTreeSet::new();
            let mut calls = Vec::new();
            let mut pixels = 0;
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            while pixels < 2 {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "Missing preview request"
                );
                for entry in fs::read_dir(p.spool("requests")).unwrap() {
                    let request: Value =
                        serde_json::from_slice(&fs::read(entry.unwrap().path()).unwrap()).unwrap();
                    let id = request["id"].as_str().unwrap();
                    if !seen.insert(id.to_owned()) {
                        continue;
                    }
                    let action = request["action"].as_str().unwrap();
                    let args = &request["params"];
                    calls.push(action.to_owned());
                    let result = match action {
                        "_preview_cache_info" => {
                            json!({"catalog_id":"catalog","catalog_path":"/missing/Catalog.lrcat",
                            "cells":args["photo_refs"].as_array().unwrap().iter().map(|r|json!({"photo_ref":r,"last_edit_time":0})).collect::<Vec<_>>()})
                        }
                        "_sheet_members" => {
                            json!({"catalog_id":"catalog","photo_refs":args["photo_refs"]})
                        }
                        "get_photo_preview" | "_sheet_thumbnails" => {
                            pixels += 1;
                            let jpeg =
                                crate::thumbnail::encode(&RgbImage::new(200, 100), None, 512)
                                    .unwrap();
                            if action == "get_photo_preview" {
                                json!({"photo_ref":"1","filename":"a.dng","source":"thumbnail","freshness":"unverified","width":200,"height":100,
                                    "last_edit_time":0,"timings_ms":{"thumbnail":5},"thumbnail_attempts":[{"requested_edge":512}],
                                    "image":{"mime_type":"image/jpeg","data":STANDARD.encode(jpeg)}})
                            } else {
                                let folder = p
                                    .root
                                    .join("artifacts/contact-sheets")
                                    .join(args["sheet_id"].as_str().unwrap())
                                    .join(args["request_id"].as_str().unwrap());
                                crate::config::atomic_write(&folder.join("1.jpg"), &jpeg).unwrap();
                                json!({"cells":[{"number":1,"photo_ref":"2","filename":"b.dng","rating":3,"status":"ok","source":"thumbnail","freshness":"unverified",
                                    "width":200,"height":100,"last_edit_time":0,"timings_ms":{"thumbnail":5},"thumbnail_attempts":[{"requested_edge":512}]}]})
                            }
                        }
                        _ => panic!("Unexpected Lightroom action {action}"),
                    };
                    crate::config::atomic_json(
                        &p.spool("responses").join(format!("{id}.json")),
                        &json!({"id":id,"version":1,"ok":true,"result":result}),
                    )
                    .unwrap();
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            calls
        });
        let frame = preview(
            &jobs,
            json!({"catalog_id":"catalog","photo_id":"catalog:1"}),
        )
        .await
        .unwrap();
        assert_eq!(frame["freshness"], "unverified");
        // Diagnostics stay out of a successful preview.
        for key in [
            "last_edit_time",
            "timings_ms",
            "thumbnail_attempts",
            "bytes",
        ] {
            assert!(frame.get(key).is_none(), "{key}");
        }
        assert_eq!(frame["filename"], "a.dng");
        let sheet = crate::contact_sheet::create(
            &jobs,
            json!({"catalog_id":"catalog","photo_refs":["2"],"page_size":5}),
        )
        .await
        .unwrap();
        // A successful cell is its reference and filename; freshness and source once.
        assert_eq!(
            sheet["cells"][0],
            json!({"photo_ref":"2","filename":"b.dng"})
        );
        assert_eq!(sheet["freshness"], "unverified");
        assert_eq!(sheet["source"], "thumbnail");
        assert!(sheet["expires_at"].as_u64().unwrap() >= crate::now() + 3500);
        assert_eq!(
            responder.await.unwrap(),
            [
                "_preview_cache_info",
                "get_photo_preview",
                "_sheet_members",
                "_preview_cache_info",
                "_sheet_thumbnails"
            ]
        );
        let before = fs::read_dir(paths.spool("requests")).unwrap().count();
        assert!(
            preview(
                &jobs,
                json!({"catalog_id":"catalog","photo_id":"catalog:1","mode":"fresh"})
            )
            .await
            .unwrap_err()
            .to_string()
            .starts_with("FRESH_PREVIEW_UNAVAILABLE:")
        );
        assert_eq!(
            fs::read_dir(paths.spool("requests")).unwrap().count(),
            before
        );
    }
    fn fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let temp = tempfile::tempdir().unwrap();
        let catalog = temp.path().join("Catalog.lrcat");
        let root = temp.path().join("Catalog Previews.lrdata");
        fs::create_dir(&root).unwrap();
        let db = Connection::open(root.join("previews.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE StoreInfo(version); INSERT INTO StoreInfo VALUES(13);
            CREATE TABLE ImageCacheEntry(imageId,uuid,digest,orientation);
            CREATE TABLE PyramidLevel(uuid,digest,longDimension,width,height);",
        )
        .unwrap();
        db.execute(
            "INSERT INTO ImageCacheEntry VALUES(1,?,?,'DA')",
            rusqlite::params![UUID, DIGEST],
        )
        .unwrap();
        db.execute(
            "INSERT INTO PyramidLevel VALUES(?,?,100,100,60)",
            rusqlite::params![UUID, DIGEST],
        )
        .unwrap();
        let folder = root.join("1/17AB");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("{UUID}-{DIGEST}_100"));
        let mut bytes = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 95);
        encoder
            .set_icc_profile(ColorProfile::new_adobe_rgb().encode().unwrap())
            .unwrap();
        encoder
            .encode_image(&RgbImage::from_pixel(100, 60, image::Rgb([90, 140, 180])))
            .unwrap();
        fs::write(&file, bytes).unwrap();
        drop(db);
        (temp, catalog, file)
    }
    #[tokio::test]
    async fn native_preview_can_catch_up_after_an_unverified_sdk_frame_was_cached() {
        let (temp, catalog, file) = fixture();
        let native = fs::read(&file).unwrap();
        fs::remove_file(&file).unwrap();
        crate::config::private_dir(temp.path()).unwrap();
        let cache = temp.path().join("artifacts/thumbnail-cache");
        crate::config::private_dir(&temp.path().join("artifacts")).unwrap();
        crate::config::private_dir(&cache).unwrap();
        // Seed the persisted v2 format with an SDK frame observed at edit time 0.
        // Its pixels can still lag that edit; the cache never certifies freshness.
        let key = crate::jobs::digest(&json!(["thumbnail-v2", "catalog", "1", 0, 64]));
        let jpeg = crate::thumbnail::encode(&RgbImage::new(16, 16), None, 64).unwrap();
        crate::config::atomic_json(&cache.join(format!("{key}.json")), &json!({"key":key,
            "result":{"photo_ref":"1","last_edit_time":0,"width":16,"height":16},"jpeg":STANDARD.encode(jpeg)})).unwrap();
        let info = json!({"catalog_id":"catalog","catalog_path":catalog,"cells":[{"photo_ref":"1","last_edit_time":0}]});
        let read = || async {
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    if let Some(mut frames) =
                        read_candidates(info.clone(), temp.path().to_path_buf(), vec![false], 64)
                            .await
                    {
                        break frames.pop().flatten().unwrap();
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .unwrap()
        };
        assert_eq!(read().await.result["cache"]["kind"], "bridge_thumbnail");
        fs::write(file, native).unwrap();
        let refreshed = read().await;
        assert_eq!(refreshed.result["cache"]["digest"], DIGEST);
        assert_eq!(refreshed.result["freshness"], "unverified");
        assert_eq!(refreshed.result["height"], 64);
    }
    #[tokio::test]
    async fn watcher_publishes_a_new_file_atomically_with_exact_edit_identity() {
        let (temp, catalog, file) = fixture();
        let jpeg = fs::read(&file).unwrap();
        fs::remove_file(&file).unwrap();
        let folder = temp.path().join("race");
        crate::config::private_dir(&folder).unwrap();
        let info =
            json!({"catalog_path":catalog,"cells":[{"photo_ref":"catalog:1","last_edit_time":0}]});
        let waiter = watch(
            info,
            temp.path().to_path_buf(),
            folder.clone(),
            64,
            Duration::from_millis(5),
        );
        let observation = async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            assert!(!folder.join("1.json").exists());
            fs::write(file, jpeg).unwrap();
            loop {
                if folder.join("1.json").exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let meta: Value =
                serde_json::from_slice(&fs::read(folder.join("1.json")).unwrap()).unwrap();
            assert_eq!(meta["photo_ref"], "catalog:1");
            assert_eq!(meta["last_edit_time"], 0);
            assert_eq!(meta["freshness"], "unverified");
            assert_eq!(
                crate::contact_sheet::decode_bytes(&fs::read(folder.join("1.jpg")).unwrap())
                    .unwrap()
                    .dimensions(),
                (38, 64)
            );
        };
        tokio::select! {_=waiter=>panic!("watcher should remain owned by request"),r=tokio::time::timeout(Duration::from_secs(2),observation)=>r.unwrap()};
    }
    #[test]
    fn large_lightroom_cache_level_is_resized_with_profile_and_orientation() {
        let (_temp, catalog, file) = fixture();
        let db = Connection::open(
            file.parent()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("previews.db"),
        )
        .unwrap();
        db.execute(
            "UPDATE PyramidLevel SET longDimension=3000,width=3000,height=1800",
            [],
        )
        .unwrap();
        let large = file.with_file_name(format!("{UUID}-{DIGEST}_3000"));
        let pixels = RgbImage::from_pixel(3000, 1800, image::Rgb([80, 110, 140]));
        let bytes = crate::thumbnail::encode(
            &pixels,
            Some(ColorProfile::new_adobe_rgb().encode().unwrap()),
            3000,
        )
        .unwrap();
        fs::write(large, bytes).unwrap();
        let frame = Cache::open(&catalog)
            .unwrap()
            .read(&json!({"photo_ref":"catalog:1","last_edit_time":0}), 512)
            .unwrap();
        assert_eq!(frame.result["cache"]["input_width"], 3000);
        assert_eq!(frame.result["height"], 512);
        assert_eq!(frame.result["width"], 307);
        assert_eq!(frame.result["cache"]["color_conversion"], false);
        assert!(
            JpegDecoder::new(Cursor::new(frame.jpeg))
                .unwrap()
                .icc_profile()
                .unwrap()
                .is_some()
        );
    }
    #[test]
    fn exact_mapped_level_is_normalized_without_modifying_the_cache() {
        let (_temp, catalog, file) = fixture();
        let dbfile = file
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("previews.db");
        let before_db = fs::read(&dbfile).unwrap();
        let before_jpeg = fs::read(&file).unwrap();
        let mut cache = Cache::open(&catalog).unwrap();
        let frame = cache
            .read(&json!({"photo_ref":"catalog:1","last_edit_time":0}), 64)
            .unwrap();
        assert_eq!(frame.result["source"], "cache");
        assert_eq!(frame.result["freshness"], "unverified");
        assert_eq!(frame.result["width"], 38);
        assert_eq!(frame.result["height"], 64);
        assert_eq!(frame.result["cache"]["digest"], DIGEST);
        assert_eq!(frame.result["cache"]["modified_after_last_edit"], true);
        assert!(cache.db.execute("DELETE FROM ImageCacheEntry", []).is_err());
        assert!(cache.read(&json!({"photo_ref":"catalog:2"}), 64).is_err());
        assert!(
            cache
                .read(
                    &json!({"photo_ref":"catalog:1","last_edit_time":9000000000_f64}),
                    64
                )
                .is_err()
        );
        assert_eq!(fs::read(dbfile).unwrap(), before_db);
        assert_eq!(fs::read(file).unwrap(), before_jpeg);
    }
    #[test]
    fn unsupported_missing_and_malformed_cache_entries_are_misses() {
        let (_temp, catalog, file) = fixture();
        let mut cache = Cache::open(&catalog).unwrap();
        assert!(cache.read(&json!({"photo_ref":"catalog:1"}), 512).is_err());
        fs::write(&file, b"invalid").unwrap();
        assert!(cache.read(&json!({"photo_ref":"catalog:1"}), 64).is_err());
        fs::remove_file(file).unwrap();
        assert!(cache.read(&json!({"photo_ref":"catalog:1"}), 64).is_err());
        let writable = Connection::open(cache.root.join("previews.db")).unwrap();
        writable
            .execute("UPDATE StoreInfo SET version=99", [])
            .unwrap();
        assert!(Cache::open(&catalog).is_err());
    }
    #[test]
    fn stale_digest_files_are_not_substituted_and_unsafe_ids_are_rejected() {
        let (_temp, catalog, file) = fixture();
        let mut cache = Cache::open(&catalog).unwrap();
        let writable = Connection::open(cache.root.join("previews.db")).unwrap();
        writable
            .execute(
                "UPDATE ImageCacheEntry SET digest='00000000000000000000000000000000'",
                [],
            )
            .unwrap();
        assert!(file.exists());
        assert!(cache.read(&json!({"photo_ref":"catalog:1"}), 64).is_err());
        writable
            .execute("UPDATE ImageCacheEntry SET uuid='../outside'", [])
            .unwrap();
        assert!(cache.read(&json!({"photo_ref":"catalog:1"}), 64).is_err());
    }
    #[test]
    fn colour_conversion_changes_adobe_rgb_but_preserves_neutral_srgb() {
        let rgb = RgbImage::from_pixel(1, 1, image::Rgb([90, 140, 180]));
        let srgb = to_srgb(&rgb, &ColorProfile::new_srgb()).unwrap();
        for (a, b) in rgb.as_raw().iter().zip(srgb.as_raw()) {
            assert!(a.abs_diff(*b) <= 1);
        }
        let converted = to_srgb(&rgb, &ColorProfile::new_adobe_rgb()).unwrap();
        assert_ne!(converted, rgb);
        assert!(converted[(0, 0)][0] < 85); // Adobe RGB cyan requires lower sRGB red.
    }
    #[test]
    fn all_orientation_codes_map_to_their_exif_transform() {
        for (code, exif) in [
            ("AB", 1),
            ("BA", 2),
            ("CD", 3),
            ("DC", 4),
            ("CB", 5),
            ("BC", 6),
            ("AD", 7),
            ("DA", 8),
        ] {
            assert_eq!(
                orientation(code).unwrap(),
                Orientation::from_exif(exif).unwrap()
            );
        }
        assert!(orientation("unknown").is_err());
    }
    #[cfg(unix)]
    #[test]
    fn symlink_outside_preview_root_is_rejected() {
        let (temp, catalog, file) = fixture();
        let outside = temp.path().join("outside.jpg");
        fs::rename(&file, &outside).unwrap();
        std::os::unix::fs::symlink(outside, &file).unwrap();
        assert!(
            Cache::open(&catalog)
                .unwrap()
                .read(&json!({"photo_ref":"catalog:1"}), 64)
                .is_err()
        );
    }
}
