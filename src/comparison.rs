//! Fixed initial evidence plus one accepted frame and one replaceable candidate.
//! Acceptance changes private evidence only; it never writes Lightroom settings.
use crate::{
    config::{self, Paths, atomic_write, private_dir},
    contact_sheet,
    jobs::Jobs,
    now,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use fs2::FileExt;
use image::{ImageEncoder, Rgb, RgbImage, codecs::jpeg::JpegEncoder, imageops};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Instant,
};

const TTL: u64 = 86400;
const MAX_SESSIONS: usize = 32;
const MAX_JPEG: usize = 3_500_000;
const MAX_SETTINGS: usize = 1_000_000;
#[derive(Serialize, Deserialize)]
struct Frame {
    id: String,
    captured_at: u64,
    width: u32,
    height: u32,
    jpeg_sha256: String,
    settings: Value,
    // Sessions saved by earlier versions contained only verified renders.
    #[serde(default = "render_source")]
    source: String,
    #[serde(default = "verified_freshness")]
    freshness: String,
}
fn render_source() -> String {
    "render".into()
}
fn verified_freshness() -> String {
    "verified".into()
}
impl Frame {
    fn public(&self) -> Value {
        json!({"frame_id":self.id,"captured_at":self.captured_at,"width":self.width,"height":self.height,
            "jpeg_sha256":self.jpeg_sha256,"settings_hash":crate::jobs::digest(&self.settings),
            "source":self.source,"freshness":self.freshness})
    }
}
#[derive(Serialize, Deserialize)]
struct Session {
    version: u8,
    id: String,
    catalog_id: String,
    photo_ref: String,
    size: u32,
    expires_at: u64,
    initial: Frame,
    accepted: Option<Frame>,
    candidate: Option<Frame>,
}
impl Session {
    fn accepted(&self) -> &Frame {
        self.accepted.as_ref().unwrap_or(&self.initial)
    }
    fn public(&self) -> Value {
        let initial = self.initial.public();
        let accepted = self
            .accepted
            .as_ref()
            .map(Frame::public)
            .unwrap_or_else(|| initial.clone());
        json!({"comparison_id":self.id,"catalog_id":self.catalog_id,"photo_ref":self.photo_ref,
            "expires_at":self.expires_at,"size":self.size,"initial":initial,
            "accepted_id":self.accepted().id,"accepted":accepted,
            "candidate_id":self.candidate.as_ref().map(|f|&f.id),
            "note":"Initial is fixed. Acceptance retains evidence only, not an undo or a photo edit. Expires 24 hours after capture."})
    }
}
fn uuid(s: &str) -> Result<&str> {
    ensure!(
        uuid::Uuid::parse_str(s).is_ok_and(|v| v.to_string() == s),
        "INVALID_COMPARISON: expected canonical UUID"
    );
    Ok(s)
}
fn arg<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    v[key].as_str().with_context(|| format!("Missing {key}"))
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn lock(path: &Path, root: &Path) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    if path.exists() {
        contact_sheet::checked_file(path, root)?;
    }
    let file = options.open(path)?;
    contact_sheet::checked_file(path, root)?;
    file.try_lock_exclusive()
        .context("BUSY: comparison evidence is in use; retry after the current call")?;
    Ok(file)
}
fn root(paths: &Paths) -> Result<PathBuf> {
    config::check_private(&paths.root, true)?;
    let artifacts = paths.root.join("artifacts");
    private_dir(&artifacts)?;
    let root = artifacts.join("edit-comparisons");
    private_dir(&root)?;
    Ok(root)
}
fn folder(paths: &Paths, args: &Value) -> Result<(PathBuf, File)> {
    let root = root(paths)?;
    let _gate = lock(&root.join("index.lock"), &paths.root)?;
    let folder = root.join(uuid(arg(args, "comparison_id")?)?);
    config::check_private(&folder, true)
        .context("COMPARISON_UNAVAILABLE: baseline missing or expired")?;
    let guard = lock(&folder.join("session.lock"), &paths.root)?;
    Ok((folder, guard))
}
fn load(paths: &Paths, folder: &Path, args: &Value) -> Result<Session> {
    let s: Session = serde_json::from_value(contact_sheet::read_json(
        &folder.join("session.json"),
        &paths.root,
    )?)?;
    ensure!(
        s.version == 1 && s.id == arg(args, "comparison_id")?,
        "INVALID_COMPARISON: session identity mismatch"
    );
    ensure!(
        s.catalog_id == arg(args, "catalog_id")?,
        "CATALOG_CHANGED: comparison belongs to another catalog"
    );
    ensure!(
        s.expires_at > now(),
        "COMPARISON_EXPIRED: capture a new baseline explicitly; the original baseline cannot be reconstructed from the current edit"
    );
    ensure!(
        (256..=1600).contains(&s.size),
        "Invalid comparison render size"
    );
    for f in [
        &s.initial,
        s.accepted(),
        s.candidate.as_ref().unwrap_or(&s.initial),
    ] {
        uuid(&f.id)?;
    }
    Ok(s)
}
fn save(folder: &Path, s: &Session) -> Result<()> {
    let bytes = serde_json::to_vec(s)?;
    ensure!(
        bytes.len() <= MAX_SETTINGS * 3 + 16384,
        "Comparison metadata exceeds limit"
    );
    atomic_write(&folder.join("session.json"), &bytes)
}
fn prune(folder: &Path, s: &Session) -> Result<()> {
    let keep = [
        s.initial.id.as_str(),
        s.accepted().id.as_str(),
        s.candidate.as_ref().map(|f| f.id.as_str()).unwrap_or(""),
    ];
    for e in fs::read_dir(folder)? {
        let e = e?;
        let p = e.path();
        if p.extension().is_some_and(|v| v == "jpg") {
            let name = p.file_stem().and_then(|v| v.to_str()).unwrap_or("");
            if uuid(name).is_ok() && !keep.contains(&name) {
                fs::remove_file(p)?;
            }
        }
    }
    Ok(())
}
// Called with index.lock held; every operation obtains it before its session lock.
fn cleanup(paths: &Paths, root: &Path) -> Result<usize> {
    let mut count = 0;
    for e in fs::read_dir(root)? {
        let e = e?;
        if uuid(&e.file_name().to_string_lossy()).is_err() {
            continue;
        }
        let p = e.path();
        config::check_private(&p, true)?;
        let expiry = if p.join("session.json").exists() {
            contact_sheet::read_json(&p.join("session.json"), &paths.root)?["expires_at"]
                .as_u64()
                .unwrap_or(u64::MAX)
        } else {
            e.metadata()?
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs()
                + TTL
        };
        if expiry <= now()
            && let Ok(guard) = lock(&p.join("session.lock"), &paths.root)
        {
            drop(guard);
            fs::remove_dir_all(&p)?;
            continue;
        }
        count += 1;
    }
    Ok(count)
}
fn slots() -> &'static Arc<tokio::sync::Semaphore> {
    static S: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    S.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(2)))
}
struct RenderedFrame {
    photo_ref: String,
    frame: Frame,
    bytes: Vec<u8>,
    pixels: RgbImage,
    profile: Option<Vec<u8>>,
    timing: Value,
    edit_preferences: Value,
    fallback_reason: Value,
}
fn preview_mode(args: &Value) -> Result<&str> {
    let mode = args["mode"].as_str().unwrap_or("auto");
    ensure!(
        ["auto", "fast", "fresh"].contains(&mode),
        "Invalid comparison preview mode"
    );
    Ok(mode)
}
async fn render(
    jobs: &Jobs,
    catalog: &str,
    photo: &str,
    size: u32,
    mode: &str,
) -> Result<RenderedFrame> {
    let start = Instant::now();
    let v = crate::preview_cache::race_call(
        jobs,
        "_comparison_preview",
        json!({"catalog_id":catalog,"photo_id":photo,"size":size,"mode":mode}),
        90,
    )
    .await?;
    let bridge_ms = start.elapsed().as_secs_f64() * 1000.0;
    let fresh = mode == "fresh";
    tokio::task::spawn_blocking(move || {
        let start = Instant::now();
        let mut rendered = validate_render(v, size, fresh)?;
        rendered.timing["bridge"] = json!(bridge_ms);
        rendered.timing["decode"] = json!(start.elapsed().as_secs_f64() * 1000.0);
        Ok(rendered)
    })
    .await?
}
fn validate_render(mut v: Value, size: u32, fresh: bool) -> Result<RenderedFrame> {
    let verified = v["source"] == "render" && v["freshness"] == "verified";
    let thumbnail =
        (v["source"] == "thumbnail" || v["source"] == "cache") && v["freshness"] == "unverified";
    ensure!(
        verified || (!fresh && thumbnail),
        "UNVERIFIED_PREVIEW: invalid preview provenance or fresh render required"
    );
    ensure!(
        v["image"]["mime_type"] == "image/jpeg",
        "Invalid comparison image type"
    );
    let encoded = arg(&v["image"], "data")?;
    ensure!(
        encoded.len() <= MAX_JPEG.div_ceil(3) * 4,
        "Comparison image exceeds limit"
    );
    let bytes = STANDARD.decode(encoded)?;
    let (image, profile) = contact_sheet::decode_profiled(&bytes)?;
    let max_edge = if verified { size } else { 2000 };
    ensure!(
        image.width() <= max_edge
            && image.height() <= max_edge
            && v["width"] == image.width()
            && v["height"] == image.height(),
        "Comparison dimensions mismatch"
    );
    let photo_ref = arg(&v, "photo_ref")?.to_owned();
    let settings = v["settings"].take();
    ensure!(
        settings.is_object() && serde_json::to_vec(&settings)?.len() <= MAX_SETTINGS,
        "Invalid or oversized comparison settings"
    );
    let f = Frame {
        id: uuid::Uuid::new_v4().to_string(),
        captured_at: now(),
        width: image.width(),
        height: image.height(),
        jpeg_sha256: hash(&bytes),
        settings,
        source: arg(&v, "source")?.into(),
        freshness: arg(&v, "freshness")?.into(),
    };
    Ok(RenderedFrame {
        photo_ref,
        frame: f,
        bytes,
        pixels: image,
        profile,
        timing: v["timings_ms"].take(),
        edit_preferences: v["edit_preferences"].take(),
        fallback_reason: v["fallback_reason"].take(),
    })
}
fn bytes(paths: &Paths, folder: &Path, f: &Frame) -> Result<Vec<u8>> {
    let p = folder.join(format!("{}.jpg", uuid(&f.id)?));
    contact_sheet::checked_file(&p, &paths.root)?;
    ensure!(
        fs::metadata(&p)?.len() <= MAX_JPEG as u64,
        "Stored comparison image exceeds limit"
    );
    let bytes = fs::read(p)?;
    ensure!(
        hash(&bytes) == f.jpeg_sha256,
        "COMPARISON_CORRUPT: saved image checksum mismatch"
    );
    Ok(bytes)
}
fn image_payload(bytes: &[u8], w: u32, h: u32) -> Value {
    json!({"width":w,"height":h,"bytes":bytes.len(),"image":{"mime_type":"image/jpeg","data":STANDARD.encode(bytes)}})
}
pub async fn capture(jobs: &Jobs, args: Value) -> Result<Value> {
    let started = Instant::now();
    let _permit = slots()
        .clone()
        .try_acquire_owned()
        .context("BUSY: two comparison renders are already in flight")?;
    let root = root(&jobs.paths)?;
    let (id, folder, guard) = {
        let _gate = lock(&root.join("index.lock"), &jobs.paths.root)?;
        ensure!(
            cleanup(&jobs.paths, &root)? < MAX_SESSIONS,
            "COMPARISON_LIMIT: 32 baselines retained; reuse an existing baseline or wait for 24-hour expiry"
        );
        let id = uuid::Uuid::new_v4().to_string();
        let folder = root.join(&id);
        private_dir(&folder)?;
        let guard = lock(&folder.join("session.lock"), &jobs.paths.root)?;
        (id, folder, guard)
    };
    let result = async {
        let size = args["size"].as_u64().unwrap_or(1024) as u32;
        let catalog = arg(&args, "catalog_id")?;
        let RenderedFrame {
            photo_ref,
            frame: initial,
            bytes,
            mut timing,
            edit_preferences,
            fallback_reason,
            ..
        } = render(
            jobs,
            catalog,
            arg(&args, "photo_id")?,
            size,
            preview_mode(&args)?,
        )
        .await?;
        let s = Session {
            version: 1,
            id,
            catalog_id: catalog.into(),
            photo_ref,
            size,
            expires_at: now() + TTL,
            initial,
            accepted: None,
            candidate: None,
        };
        atomic_write(&folder.join(format!("{}.jpg", s.initial.id)), &bytes)?;
        save(&folder, &s)?;
        let mut r = s.public();
        // The adapter already read this state for evidence association. Return it
        // with the image so an editor need not make a second settings request.
        r["settings"] = s.initial.settings.clone();
        r["edit_preferences"] = edit_preferences;
        r["fallback_reason"] = fallback_reason;
        r["image"] = image_payload(&bytes, s.initial.width, s.initial.height)["image"].take();
        timing["total"] = json!(started.elapsed().as_secs_f64() * 1000.0);
        r["timings_ms"] = timing;
        Ok::<_, anyhow::Error>(r)
    }
    .await;
    drop(guard);
    if result.is_err() {
        let _ = fs::remove_dir_all(folder);
    }
    result
}
fn changed_keys(a: &Value, b: &Value) -> Vec<String> {
    let keys = a
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
        .chain(b.as_object().into_iter().flat_map(|m| m.keys()))
        .collect::<BTreeSet<_>>();
    keys.into_iter()
        .filter(|k| a.get(*k) != b.get(*k))
        .cloned()
        .collect()
}
fn fit_panel(img: RgbImage, cell: u32) -> RgbImage {
    let ratio = (cell as f64 / img.width() as f64)
        .min(cell as f64 / img.height() as f64)
        .min(1.0);
    imageops::resize(
        &img,
        (img.width() as f64 * ratio).round().max(1.0) as u32,
        (img.height() as f64 * ratio).round().max(1.0) as u32,
        imageops::FilterType::Triangle,
    )
}
fn compose(
    initial: &[u8],
    accepted: Option<&[u8]>,
    current: (RgbImage, Option<Vec<u8>>),
) -> Result<Value> {
    let gap = 16;
    let width = 2000;
    let count = if accepted.is_some() { 3 } else { 2 };
    let cell = (width - gap * (count + 1)) / count;
    let mut frames = vec![("INITIAL", contact_sheet::decode_profiled(initial)?)];
    if let Some(b) = accepted {
        frames.push(("PREVIOUS ACCEPTED", contact_sheet::decode_profiled(b)?));
    }
    frames.push(("CURRENT", current));
    let (profile, mixed) =
        contact_sheet::output_profile(frames.iter().map(|(_, (_, profile))| profile))?;
    let panels = frames
        .into_iter()
        .map(|(label, (pixels, profile))| {
            Ok((
                label,
                contact_sheet::convert_profile(fit_panel(pixels, cell), profile, mixed)?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    // Equal comparison areas, sized to the rendered content rather than a square.
    // This avoids large empty bands for landscape photos without changing framing.
    let image_height = panels
        .iter()
        .map(|(_, img)| img.height())
        .max()
        .unwrap_or(1);
    let height = image_height + 64;
    let mut canvas = RgbImage::from_pixel(width, height, Rgb([28, 28, 28]));
    for (i, (label, img)) in panels.iter().enumerate() {
        let x = gap + i as u32 * (cell + gap);
        contact_sheet::text(&mut canvas, x, 16, label, cell);
        imageops::overlay(
            &mut canvas,
            img,
            (x + (cell - img.width()) / 2) as i64,
            (48 + (image_height - img.height()) / 2) as i64,
        );
    }
    let mut jpeg = vec![];
    for quality in [85, 70, 55, 40] {
        jpeg.clear();
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, quality);
        if let Some(profile) = &profile {
            encoder.set_icc_profile(profile.clone())?;
        }
        encoder.encode_image(&canvas)?;
        if jpeg.len() <= MAX_JPEG {
            break;
        }
    }
    ensure!(
        jpeg.len() <= MAX_JPEG,
        "Comparison exceeds image payload limit"
    );
    Ok(image_payload(&jpeg, width, height))
}
pub async fn compare(jobs: &Jobs, args: Value) -> Result<Value> {
    let started = Instant::now();
    let permit = slots()
        .clone()
        .try_acquire_owned()
        .context("BUSY: two comparison renders are already in flight")?;
    let (folder, guard) = folder(&jobs.paths, &args)?;
    let mut s = load(&jobs.paths, &folder, &args)?;
    prune(&folder, &s)?;
    let initial = bytes(&jobs.paths, &folder, &s.initial)?;
    let accepted = s
        .accepted
        .as_ref()
        .map(|f| bytes(&jobs.paths, &folder, f))
        .transpose()?;
    let RenderedFrame {
        photo_ref,
        frame: candidate,
        bytes: current,
        pixels,
        profile,
        mut timing,
        fallback_reason,
        ..
    } = render(
        jobs,
        &s.catalog_id,
        &s.photo_ref,
        s.size,
        preview_mode(&args)?,
    )
    .await?;
    ensure!(
        photo_ref == s.photo_ref,
        "PHOTO_CHANGED: comparison render belongs to another photo"
    );
    ensure!(
        s.expires_at > now(),
        "COMPARISON_EXPIRED: comparison expired during rendering"
    );
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let _guard = guard;
        let compose_started = Instant::now();
        let mut result = compose(&initial, accepted.as_deref(), (pixels, profile))?;
        timing["compose"] = json!(compose_started.elapsed().as_secs_f64() * 1000.0);
        result["changed_keys_from_initial"] =
            json!(changed_keys(&s.initial.settings, &candidate.settings));
        result["changed_keys_from_accepted"] = if s.accepted.is_some() {
            json!(changed_keys(&s.accepted().settings, &candidate.settings))
        } else {
            result["changed_keys_from_initial"].clone()
        };
        result["panels"] = json!([
            json!({"label":"Initial","frame":s.initial.public()}),
            json!({"label":"Previous accepted","frame":s.accepted().public()}),
            json!({"label":"Current","frame":candidate.public()})
        ]);
        if s.accepted.is_none() {
            result["panels"].as_array_mut().unwrap().remove(1);
        }
        let save_started = Instant::now();
        s.candidate = Some(candidate);
        let candidate = s.candidate.as_ref().unwrap();
        let path = folder.join(format!("{}.jpg", candidate.id));
        atomic_write(&path, &current)?;
        if let Err(e) = save(&folder, &s) {
            let _ = fs::remove_file(path);
            return Err(e);
        }
        // Commit precedes cleanup so a crash cannot leave a pointer to a deleted image.
        if let Err(e) = prune(&folder, &s) {
            tracing::warn!(error=%e,"Comparison artifact cleanup deferred");
        }
        let public = s.public();
        for (k, v) in public.as_object().unwrap() {
            result[k] = v.clone();
        }
        timing["persist"] = json!(save_started.elapsed().as_secs_f64() * 1000.0);
        timing["total"] = json!(started.elapsed().as_secs_f64() * 1000.0);
        result["timings_ms"] = timing;
        result["fallback_reason"] = fallback_reason;
        Ok(result)
    })
    .await?
}
fn accept_candidate(s: &mut Session, candidate: &str, expected: &str) -> Result<()> {
    uuid(candidate)?;
    uuid(expected)?;
    if s.accepted().id == candidate {
        return Ok(());
    }
    ensure!(
        s.accepted().id == expected,
        "COMPARISON_CONFLICT: accepted reference changed; inspect a new comparison"
    );
    s.candidate
        .as_ref()
        .filter(|f| f.id == candidate)
        .context("CANDIDATE_REPLACED: only the latest rendered candidate can be accepted")?;
    s.accepted = s.candidate.take();
    Ok(())
}
pub fn accept(paths: &Paths, args: Value) -> Result<Value> {
    let (folder, _guard) = folder(paths, &args)?;
    let mut s = load(paths, &folder, &args)?;
    accept_candidate(
        &mut s,
        arg(&args, "candidate_id")?,
        arg(&args, "expected_accepted_id")?,
    )?;
    // Confirm the selected evidence is still intact, without rerendering Lightroom.
    bytes(paths, &folder, s.accepted())?;
    save(&folder, &s)?;
    prune(&folder, &s)?;
    let mut r = s.public();
    r["accepted_candidate_id"] = json!(s.accepted().id);
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::atomic_json;
    fn fixture() -> (tempfile::TempDir, Paths, PathBuf, Session) {
        let t = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: t.path().join("state"),
        };
        paths.init().unwrap();
        let root = root(&paths).unwrap();
        let id = uuid::Uuid::new_v4().to_string();
        let folder = root.join(&id);
        private_dir(&folder).unwrap();
        let initial = frame(0.0);
        let s = Session {
            version: 1,
            id,
            catalog_id: "catalog".into(),
            photo_ref: "catalog:1".into(),
            size: 1024,
            expires_at: now() + TTL,
            initial,
            accepted: None,
            candidate: None,
        };
        (t, paths, folder, s)
    }
    fn jpeg(color: [u8; 3]) -> Vec<u8> {
        let mut b = vec![];
        JpegEncoder::new_with_quality(&mut b, 90)
            .encode_image(&RgbImage::from_pixel(200, 100, Rgb(color)))
            .unwrap();
        b
    }
    fn frame(exposure: f64) -> Frame {
        Frame {
            id: uuid::Uuid::new_v4().to_string(),
            captured_at: now(),
            width: 200,
            height: 100,
            jpeg_sha256: hash(&jpeg([150, 80, 30])),
            settings: json!({"Exposure2012":exposure,"Masks":[{"strength":exposure}]}),
            source: render_source(),
            freshness: verified_freshness(),
        }
    }
    #[test]
    fn rendered_pixels_retain_full_image_and_state_validation() {
        let encoded = jpeg([150, 80, 30]);
        let response = json!({
            "photo_ref":"catalog:1", "source":"render", "freshness":"verified",
            "width":200, "height":100, "settings":{"Exposure2012":0.5},
            "image":{"mime_type":"image/jpeg", "data":STANDARD.encode(&encoded)}
        });
        let rendered = validate_render(response.clone(), 1024, true).unwrap();
        assert_eq!(rendered.bytes, encoded);
        assert_eq!(
            rendered.pixels,
            contact_sheet::decode_bytes(&encoded).unwrap()
        );
        assert_eq!(rendered.frame.settings, response["settings"]);
        assert_eq!(rendered.frame.jpeg_sha256, hash(&encoded));
        for (key, value) in [
            ("freshness", json!("unverified")),
            ("width", json!(201)),
            ("settings", json!(null)),
        ] {
            let mut invalid = response.clone();
            invalid[key] = value;
            assert!(validate_render(invalid, 1024, true).is_err());
        }
        let mut corrupt = response;
        corrupt["image"]["data"] = json!(STANDARD.encode(b"invalid JPEG"));
        assert!(validate_render(corrupt, 1024, true).is_err());
    }
    #[test]
    fn thumbnail_provenance_is_preserved_and_fresh_mode_rejects_it() {
        let response = json!({
            "photo_ref":"catalog:1", "source":"thumbnail", "freshness":"unverified",
            "width":200, "height":100, "settings":{"Exposure2012":0.5},
            "image":{"mime_type":"image/jpeg", "data":STANDARD.encode(jpeg([150,80,30]))}
        });
        // SDK dimensions may exceed the requested edge; our global bound still applies.
        let thumb = validate_render(response.clone(), 128, false).unwrap().frame;
        assert_eq!(thumb.public()["source"], "thumbnail");
        assert_eq!(thumb.public()["freshness"], "unverified");
        assert!(validate_render(response.clone(), 1024, true).is_err());
        let mut mislabeled = response;
        mislabeled["freshness"] = json!("verified");
        assert!(validate_render(mislabeled, 1024, false).is_err());
        let mut legacy = serde_json::to_value(frame(0.0)).unwrap();
        legacy.as_object_mut().unwrap().remove("source");
        legacy.as_object_mut().unwrap().remove("freshness");
        let legacy: Frame = serde_json::from_value(legacy).unwrap();
        assert_eq!(legacy.source, "render");
        assert_eq!(legacy.freshness, "verified");
        assert_eq!(preview_mode(&json!({})).unwrap(), "auto");
        assert!(preview_mode(&json!({"mode":"invalid"})).is_err());
    }
    #[test]
    fn acceptance_never_changes_initial_and_rejects_competing_or_replaced_candidates() {
        let (_t, _p, _folder, mut s) = fixture();
        let initial = serde_json::to_value(&s.initial).unwrap();
        let a = frame(0.5);
        let aid = a.id.clone();
        let first = s.initial.id.clone();
        s.candidate = Some(a);
        assert!(accept_candidate(&mut s, &aid, &uuid::Uuid::new_v4().to_string()).is_err());
        accept_candidate(&mut s, &aid, &first).unwrap();
        accept_candidate(&mut s, &aid, &first).unwrap(); // lost response retry is harmless
        assert!(s.candidate.is_none());
        let b = frame(1.0);
        let bid = b.id.clone();
        s.candidate = Some(b);
        let before_failed_acceptance = serde_json::to_value(&s).unwrap();
        assert!(accept_candidate(&mut s, &bid, &first).is_err());
        assert!(accept_candidate(&mut s, &uuid::Uuid::new_v4().to_string(), &aid).is_err());
        assert_eq!(serde_json::to_value(&s).unwrap(), before_failed_acceptance);
        accept_candidate(&mut s, &bid, &aid).unwrap();
        assert_eq!(serde_json::to_value(&s.initial).unwrap(), initial);
        assert_eq!(s.accepted().settings["Exposure2012"], 1.0);
    }
    #[test]
    fn persistence_binds_catalog_expiry_identity_and_checks_image_integrity() {
        let (_t, p, folder, s) = fixture();
        save(&folder, &s).unwrap();
        assert_eq!(
            fs::read(folder.join("session.json")).unwrap(),
            serde_json::to_vec(&s).unwrap()
        );
        let args = json!({"comparison_id":s.id,"catalog_id":"catalog"});
        assert_eq!(load(&p, &folder, &args).unwrap().initial.id, s.initial.id);
        assert!(
            load(
                &p,
                &folder,
                &json!({"comparison_id":s.id,"catalog_id":"other"})
            )
            .is_err()
        );
        assert!(
            load(
                &p,
                &folder,
                &json!({"comparison_id":uuid::Uuid::new_v4().to_string(),"catalog_id":"catalog"})
            )
            .is_err()
        );
        let image = folder.join(format!("{}.jpg", s.initial.id));
        atomic_write(&image, &jpeg([150, 80, 30])).unwrap();
        assert!(bytes(&p, &folder, &s.initial).is_ok());
        atomic_write(&image, &jpeg([1, 2, 3])).unwrap();
        assert!(bytes(&p, &folder, &s.initial).is_err());
        let mut expired = s;
        expired.expires_at = now();
        save(&folder, &expired).unwrap();
        assert!(load(&p, &folder, &args).is_err());
        assert!(uuid("../outside").is_err());
    }
    #[test]
    fn cleanup_keeps_live_sessions_and_only_retains_three_referenced_frames() {
        let (_t, p, folder, mut s) = fixture();
        s.accepted = Some(frame(0.5));
        s.candidate = Some(frame(1.0));
        for f in [&s.initial, s.accepted(), s.candidate.as_ref().unwrap()] {
            atomic_write(&folder.join(format!("{}.jpg", f.id)), &jpeg([150, 80, 30])).unwrap();
        }
        let orphan = folder.join(format!("{}.jpg", uuid::Uuid::new_v4()));
        atomic_write(&orphan, b"orphan").unwrap();
        save(&folder, &s).unwrap();
        prune(&folder, &s).unwrap();
        assert!(!orphan.exists());
        assert_eq!(
            fs::read_dir(&folder)
                .unwrap()
                .filter(|e| e
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "jpg"))
                .count(),
            3
        );
        s.expires_at = now();
        save(&folder, &s).unwrap();
        let guard = lock(&folder.join("session.lock"), &p.root).unwrap();
        let root = root(&p).unwrap();
        assert_eq!(cleanup(&p, &root).unwrap(), 1);
        assert!(folder.exists());
        drop(guard);
        assert_eq!(cleanup(&p, &root).unwrap(), 0);
        assert!(!folder.exists());
    }
    #[test]
    fn panels_keep_initial_and_current_pixels_in_order_with_bounded_output() {
        let before = jpeg([220, 20, 20]);
        let after = jpeg([20, 20, 220]);
        let accepted = jpeg([20, 220, 20]);
        for middle in [None, Some(accepted.as_slice())] {
            let result = compose(
                &before,
                middle,
                contact_sheet::decode_profiled(&after).unwrap(),
            )
            .unwrap();
            let b = STANDARD
                .decode(result["image"]["data"].as_str().unwrap())
                .unwrap();
            let img = contact_sheet::decode_bytes(&b).unwrap();
            assert_eq!(img.width(), 2000);
            assert!(img.height() <= 2000 && b.len() <= MAX_JPEG);
            let count = if middle.is_some() { 3 } else { 2 };
            let cell = (2000 - 16 * (count + 1)) / count;
            assert_eq!(img.height(), 164); // 100-pixel fixture plus labels/padding
            let y = 98;
            let first = img.get_pixel(16 + cell / 2, y);
            let last = img.get_pixel(16 + (count - 1) * (cell + 16) + cell / 2, y);
            assert!(first[0] > 190 && first[2] < 50);
            assert!(last[2] > 190 && last[0] < 50);
            if middle.is_some() {
                assert!(img.get_pixel(16 + cell + 16 + cell / 2, y)[1] > 190);
            }
        }
        assert!(
            compose(
                b"invalid",
                None,
                contact_sheet::decode_profiled(&after).unwrap()
            )
            .is_err()
        );
    }
    #[test]
    fn comparison_preserves_shared_icc_and_converts_mixed_profiles_to_srgb() {
        let adobe = moxcms::ColorProfile::new_adobe_rgb().encode().unwrap();
        let srgb = moxcms::ColorProfile::new_srgb().encode().unwrap();
        let pixels = RgbImage::from_pixel(200, 100, Rgb([90, 140, 180]));
        let initial = crate::thumbnail::encode(&pixels, Some(adobe.clone()), 512).unwrap();
        for profile in [adobe.clone(), srgb.clone()] {
            let current = crate::thumbnail::encode(&pixels, Some(profile.clone()), 512).unwrap();
            let result = compose(
                &initial,
                None,
                contact_sheet::decode_profiled(&current).unwrap(),
            )
            .unwrap();
            let output = STANDARD
                .decode(result["image"]["data"].as_str().unwrap())
                .unwrap();
            let (image, actual_profile) = contact_sheet::decode_profiled(&output).unwrap();
            if profile == srgb {
                // Independently encoded ICC creation timestamps may differ.
                let mut actual_profile = actual_profile.unwrap();
                let mut expected_profile = srgb.clone();
                actual_profile[24..36].fill(0);
                expected_profile[24..36].fill(0);
                assert_eq!(actual_profile, expected_profile);
                let source = contact_sheet::decode_bytes(&initial).unwrap();
                let expected =
                    crate::preview_cache::to_srgb(&source, &moxcms::ColorProfile::new_adobe_rgb())
                        .unwrap();
                let actual = image.get_pixel(500, 98);
                for channel in 0..3 {
                    assert!(actual[channel].abs_diff(expected.get_pixel(100, 50)[channel]) <= 3);
                }
            } else {
                assert_eq!(actual_profile, Some(adobe.clone()));
            }
        }
    }
    #[test]
    fn setting_changes_include_nested_masks_and_missing_keys_without_quality_scores() {
        assert_eq!(
            changed_keys(
                &json!({"Masks":[1],"A":null,"Keep":1}),
                &json!({"Masks":[2],"Keep":1,"B":0})
            ),
            vec!["A", "B", "Masks"]
        );
    }
    #[cfg(unix)]
    #[test]
    fn linked_evidence_and_session_directories_are_rejected() {
        let (_t, p, folder, s) = fixture();
        save(&folder, &s).unwrap();
        let real = folder.join("real.jpg");
        atomic_write(&real, &jpeg([150, 80, 30])).unwrap();
        std::os::unix::fs::symlink(&real, folder.join(format!("{}.jpg", s.initial.id))).unwrap();
        assert!(bytes(&p, &folder, &s.initial).is_err());
        let id = uuid::Uuid::new_v4().to_string();
        std::os::unix::fs::symlink(&folder, root(&p).unwrap().join(&id)).unwrap();
        assert!(super::folder(&p, &json!({"comparison_id":id})).is_err());
    }
    #[tokio::test]
    async fn full_workflow_renders_once_per_call_and_reuses_initial_across_acceptance() {
        let (_t, paths, _folder, _s) = fixture();
        let jobs = Jobs {
            store: crate::store::Store::new(paths.root.join("test.sqlite")).unwrap(),
            bridge: crate::bridge::Bridge::new(paths.clone(), 5),
            config: paths.load().unwrap(),
            paths: paths.clone(),
        };
        let p = paths.clone();
        let responder = tokio::spawn(async move {
            let mut ids = BTreeSet::new();
            let mut rendered = 0;
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
            while rendered < 3 {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "Expected exactly three render requests"
                );
                for e in fs::read_dir(p.spool("requests")).unwrap() {
                    let e = e.unwrap();
                    let v: Value = serde_json::from_slice(&fs::read(e.path()).unwrap()).unwrap();
                    let id = v["id"].as_str().unwrap().to_string();
                    if !ids.insert(id.clone()) {
                        continue;
                    }
                    if v["action"] == "_preview_cache_info" {
                        atomic_json(&p.spool("responses").join(format!("{id}.json")),&json!({"id":id,"version":1,"ok":true,"result":{"catalog_id":"catalog","catalog_path":"/missing/Catalog.lrcat","cells":[{"photo_ref":"catalog:1","last_edit_time":0}]}})).unwrap();
                        continue;
                    }
                    rendered += 1;
                    assert_eq!(v["action"], "_comparison_preview");
                    assert_eq!(v["params"]["size"], 1024);
                    if rendered > 1 {
                        assert_eq!(v["params"]["photo_id"], "catalog:1");
                    }
                    let b = jpeg([150, 80, 30]);
                    atomic_json(&p.spool("responses").join(format!("{id}.json")),&json!({"id":id,"version":1,"ok":true,"result":{"photo_ref":"catalog:1","settings":{"Exposure2012":rendered},"edit_preferences":{"automatic_snapshots":false,"automatic_conflict_checks":false,"final_visual_review":false},"source":"thumbnail","freshness":"unverified","width":200,"height":100,"image":{"mime_type":"image/jpeg","data":STANDARD.encode(b)}}})).unwrap();
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            rendered
        });
        let baseline = capture(&jobs, json!({"catalog_id":"catalog","photo_id":"1"}))
            .await
            .unwrap();
        assert_eq!(baseline["settings"], json!({"Exposure2012":1}));
        assert_eq!(baseline["edit_preferences"]["final_visual_review"], false);
        assert!(baseline["timings_ms"]["bridge"].is_number());
        let args = json!({"catalog_id":"catalog","comparison_id":baseline["comparison_id"]});
        let first = compare(&jobs, args.clone()).await.unwrap();
        assert_eq!(first["panels"].as_array().unwrap().len(), 2);
        accept(&paths,json!({"catalog_id":"catalog","comparison_id":baseline["comparison_id"],"candidate_id":first["candidate_id"],"expected_accepted_id":first["accepted_id"]})).unwrap();
        let second = compare(&jobs, args).await.unwrap();
        assert_eq!(second["panels"].as_array().unwrap().len(), 3);
        assert_eq!(second["initial"], baseline["initial"]);
        assert_eq!(second["accepted_id"], first["candidate_id"]);
        assert_eq!(responder.await.unwrap(), 3);
    }
}
