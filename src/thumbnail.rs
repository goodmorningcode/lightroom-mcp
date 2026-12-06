//! Reuse valid SDK pixels, even when Lightroom ignores requested dimensions.
use crate::config::{Paths, ephemeral_json, private_dir};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageDecoder, ImageEncoder, codecs::jpeg::JpegEncoder};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
    time::Duration,
};

pub const MAX_INPUT: u64 = 40 * 1024 * 1024;
pub const MAX_PIXELS: u64 = 100_000_000;
const MAX_CACHE: u64 = 5 * 1024 * 1024;
const TTL: u64 = 86400;
fn slots() -> &'static Arc<tokio::sync::Semaphore> {
    static S: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    S.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(2)))
}
pub fn prepare(paths: &Paths) -> Result<()> {
    let directory = paths.root.join("artifacts/sdk-previews");
    private_dir(&directory)?;
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|x| x != "jpg")
            || path
                .file_stem()
                .and_then(|x| x.to_str())
                .is_none_or(|x| uuid::Uuid::parse_str(x).is_err())
        {
            continue;
        }
        let meta = std::fs::symlink_metadata(&path)?;
        if meta.is_file()
            && !crate::config::is_link(&meta)
            && meta.modified()?.elapsed().unwrap_or_default().as_secs() > TTL
        {
            std::fs::remove_file(path)?;
        }
    }
    Ok(())
}
/// Dimensions after fitting the long edge into `size`; never enlarged.
pub fn fitted(width: u32, height: u32, size: u32) -> (u32, u32) {
    let ratio = (size as f64 / width as f64)
        .min(size as f64 / height as f64)
        .min(1.0);
    (
        (width as f64 * ratio).round().max(1.0) as u32,
        (height as f64 * ratio).round().max(1.0) as u32,
    )
}
pub fn encode(pixels: &image::RgbImage, profile: Option<Vec<u8>>, size: u32) -> Result<Vec<u8>> {
    let (width, height) = fitted(pixels.width(), pixels.height(), size);
    let resized;
    let pixels = if (width, height) != pixels.dimensions() {
        resized =
            image::imageops::resize(pixels, width, height, image::imageops::FilterType::Triangle);
        &resized
    } else {
        pixels
    };
    let mut bytes = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 85);
    if let Some(profile) = profile {
        encoder.set_icc_profile(profile)?;
    }
    encoder.encode_image(pixels)?;
    ensure!(
        bytes.len() <= 3_500_000,
        "Resized preview exceeds output limit"
    );
    Ok(bytes)
}
/// A photo reference is a local ID, so the catalog is part of the identity.
fn key(catalog: &Value, photo: &Value, edited: &Value, size: u32) -> Option<String> {
    catalog.as_str()?;
    photo.as_str()?;
    edited.as_f64()?;
    Some(crate::jobs::digest(&json!([
        "thumbnail-v2",
        catalog,
        photo,
        edited,
        size
    ])))
}
fn folder(root: &Path) -> PathBuf {
    root.join("artifacts/thumbnail-cache")
}
pub fn load(
    root: &Path,
    catalog: &Value,
    photo: &Value,
    edited: &Value,
    size: u32,
) -> Option<crate::preview_cache::CachedPreview> {
    let key = key(catalog, photo, edited, size)?;
    let file = folder(root).join(format!("{key}.json"));
    let read = || -> Result<_> {
        crate::contact_sheet::checked_file(&file, root)?;
        let metadata = std::fs::metadata(&file)?;
        ensure!(
            metadata.len() <= MAX_CACHE
                && metadata.modified()?.elapsed()? < Duration::from_secs(TTL),
            "Expired thumbnail"
        );
        let mut value: Value = serde_json::from_slice(&std::fs::read(file)?)?;
        ensure!(
            value["key"] == key && value["result"]["photo_ref"] == *photo,
            "Cached identity mismatch"
        );
        let jpeg = STANDARD.decode(value["jpeg"].as_str().context("Missing cached JPEG")?)?;
        ensure!(jpeg.len() <= 3_500_000, "Cached JPEG too large");
        let header = image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(&jpeg))?;
        let (w, h) = header.dimensions();
        ensure!(
            w > 0 && h > 0 && w.max(h) <= size.min(2000),
            "Invalid cached dimensions"
        );
        let mut result = value["result"].take();
        ensure!(
            result["width"] == w && result["height"] == h,
            "Cached dimensions disagree"
        );
        if let Some(object) = result.as_object_mut() {
            for field in ["timings_ms", "thumbnail_attempts", "request_age_seconds"] {
                object.remove(field);
            }
        }
        result["source"] = json!("cache");
        result["freshness"] = json!("unverified");
        result["cache"] = json!({"kind":"bridge_thumbnail","last_edit_time_lightroom":edited,"color_conversion":false});
        Ok(crate::preview_cache::CachedPreview { result, jpeg })
    };
    read().ok()
}
fn persist(root: &Path, key: &str, mut result: Value, mut jpeg: Vec<u8>, size: u32) -> Result<()> {
    // Called only by the bounded background writer. Sheet composition can pass
    // existing JPEG bytes without spending time encoding a cache entry first.
    ensure!(jpeg.len() as u64 <= MAX_INPUT, "Cached input exceeds limit");
    let (mut width, mut height) =
        image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(&jpeg))?.dimensions();
    if width.max(height) > size || jpeg.len() > 3_500_000 {
        let (pixels, profile) = crate::contact_sheet::decode_profiled(&jpeg)?;
        jpeg = encode(&pixels, profile, size)?;
        (width, height) = fitted(pixels.width(), pixels.height(), size);
    }
    result["width"] = json!(width);
    result["height"] = json!(height);
    result["bytes"] = json!(jpeg.len());
    let directory = folder(root);
    private_dir(&directory)?;
    let mut files = Vec::new();
    for entry in std::fs::read_dir(&directory)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.len() != 69
            || !name.ends_with(".json")
            || !name.as_bytes()[..64].iter().all(|b| b.is_ascii_hexdigit())
        {
            continue;
        }
        let meta = std::fs::symlink_metadata(entry.path())?;
        if !meta.is_file() || crate::config::is_link(&meta) {
            continue;
        }
        if meta.modified()?.elapsed().unwrap_or_default().as_secs() >= TTL {
            std::fs::remove_file(entry.path())?;
        } else {
            files.push((meta.modified()?, entry.path()));
        }
    }
    files.sort_by_key(|p| p.0);
    let excess = files.len().saturating_sub(127);
    for (_, path) in files.into_iter().take(excess) {
        std::fs::remove_file(path)?;
    }
    let data = json!({"key":key,"result":result,"jpeg":STANDARD.encode(jpeg)});
    ensure!(
        serde_json::to_vec(&data)?.len() as u64 <= MAX_CACHE,
        "Cached thumbnail exceeds limit"
    );
    // Cache only: a lost or torn entry fails to parse and is re-rendered.
    ephemeral_json(&directory.join(format!("{key}.json")), &data)
}
/// Best-effort persistence never delays a response or queues unbounded work.
pub fn save_async(root: &Path, catalog: &Value, result: &Value, size: u32, jpeg: Vec<u8>) {
    let Some(key) = key(
        catalog,
        &result["photo_ref"],
        &result["last_edit_time"],
        size,
    ) else {
        return;
    };
    // One writer avoids cleanup/write races; busy requests simply skip persistence.
    static WRITER: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    let Ok(permit) = WRITER
        .get_or_init(|| Arc::new(tokio::sync::Semaphore::new(1)))
        .clone()
        .try_acquire_owned()
    else {
        return;
    };
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let root = root.to_owned();
    let mut result = result.clone();
    if let Some(v) = result.as_object_mut() {
        v.remove("image");
        v.remove("settings");
        v.remove("image_file");
    }
    runtime.spawn_blocking(move || {
        let _permit = permit;
        if let Err(error) = persist(&root, &key, result, jpeg, size) {
            tracing::debug!(%error,"Thumbnail persistence skipped");
        }
    });
}
/// Lightroom can deliver its own thumbnail level (for example 756 px for a 512
/// request). An inline JPEG whose long edge exceeds `size` is resized with its
/// ICC profile; a smaller one is kept. Reported width/height follow the pixels.
fn limit_inline(value: &mut Value, size: u32) -> Result<Vec<u8>> {
    let data = value["image"]["data"]
        .as_str()
        .context("Missing preview data")?;
    let mut bytes = STANDARD.decode(data)?;
    let (mut width, mut height) =
        image::codecs::jpeg::JpegDecoder::new(std::io::Cursor::new(&bytes))?.dimensions();
    if width.max(height) > size {
        let (pixels, profile) = crate::contact_sheet::decode_profiled(&bytes)?;
        value["sdk_dimensions"] = json!([pixels.width(), pixels.height()]);
        value["sdk_bytes"] = json!(bytes.len());
        bytes = encode(&pixels, profile, size)?;
        (width, height) = fitted(pixels.width(), pixels.height(), size);
        value["image"]["data"] = json!(STANDARD.encode(&bytes));
        value["bytes"] = json!(bytes.len());
    }
    value["width"] = json!(width);
    value["height"] = json!(height);
    Ok(bytes)
}
/// Large JPEGs cross the Lua/Rust boundary as private files, not oversized JSON.
pub async fn response(paths: Paths, catalog: Value, mut value: Value, size: u32) -> Result<Value> {
    let Some(file) = value["image_file"].as_str().map(PathBuf::from) else {
        if value["image"]["data"].is_string() {
            let permit = slots().clone().acquire_owned().await?;
            return tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let bytes = limit_inline(&mut value, size)?;
                save_async(&paths.root, &catalog, &value, size, bytes);
                Ok(value)
            })
            .await?;
        }
        return Ok(value);
    };
    let permit = slots().clone().acquire_owned().await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let directory = paths.root.join("artifacts/sdk-previews");
        ensure!(
            file.parent() == Some(directory.as_path()),
            "Unexpected SDK preview location"
        );
        crate::contact_sheet::checked_file(&file, &paths.root)?;
        let result = (|| -> Result<_> {
            ensure!(
                std::fs::metadata(&file)?.len() <= MAX_INPUT,
                "SDK preview too large"
            );
            let bytes = std::fs::read(&file)?;
            let (pixels, profile) = crate::contact_sheet::decode_profiled(&bytes)?;
            let jpeg = encode(&pixels, profile, size)?;
            let (width, height) = fitted(pixels.width(), pixels.height(), size);
            value["sdk_dimensions"] = json!([pixels.width(), pixels.height()]);
            value["sdk_bytes"] = json!(bytes.len());
            value["width"] = json!(width);
            value["height"] = json!(height);
            value["bytes"] = json!(jpeg.len());
            value["image"] = json!({"mime_type":"image/jpeg","data":STANDARD.encode(&jpeg)});
            value.as_object_mut().unwrap().remove("image_file");
            save_async(&paths.root, &catalog, &value, size, jpeg);
            Ok(value)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&file);
        }
        result
    })
    .await?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn background_cache_reuses_bounded_jpeg_and_normalizes_oversized_sdk_pixels() {
        let t = tempfile::tempdir().unwrap();
        private_dir(t.path()).unwrap();
        private_dir(&t.path().join("artifacts")).unwrap();
        for width in [200, 2048] {
            let profile = moxcms::ColorProfile::new_adobe_rgb().encode().unwrap();
            let input = encode(
                &image::RgbImage::new(width, width / 2),
                Some(profile.clone()),
                width,
            )
            .unwrap();
            let result = json!({"photo_ref":"1","last_edit_time":width,"source":"thumbnail"});
            let k = key(
                &json!("cat"),
                &result["photo_ref"],
                &result["last_edit_time"],
                512,
            )
            .unwrap();
            persist(t.path(), &k, result, input.clone(), 512).unwrap();
            let cached = load(t.path(), &json!("cat"), &json!("1"), &json!(width), 512).unwrap();
            let (pixels, icc) = crate::contact_sheet::decode_profiled(&cached.jpeg).unwrap();
            assert_eq!(pixels.dimensions(), (width.min(512), width.min(512) / 2));
            assert_eq!(icc, Some(profile));
            if width <= 512 {
                assert_eq!(cached.jpeg, input);
            }
        }
    }
    #[test]
    fn cache_is_copy_edit_and_size_specific_and_expires() {
        let t = tempfile::tempdir().unwrap();
        private_dir(t.path()).unwrap();
        private_dir(&t.path().join("artifacts")).unwrap();
        let r = json!({"photo_ref":"1","last_edit_time":12.0,"source":"thumbnail","width":8,"height":8});
        let bytes = encode(&image::RgbImage::new(8, 8), None, 512).unwrap();
        let k = key(&json!("cat"), &r["photo_ref"], &r["last_edit_time"], 512).unwrap();
        persist(t.path(), &k, r, bytes, 512).unwrap();
        assert!(load(t.path(), &json!("cat"), &json!("1"), &json!(12.0), 512).is_some());
        // The same local ID in another catalog is another photo.
        for (c, p, e, s) in [
            ("other", "1", 12.0, 512),
            ("cat", "2", 12.0, 512),
            ("cat", "1", 13.0, 512),
            ("cat", "1", 12.0, 256),
        ] {
            assert!(load(t.path(), &json!(c), &json!(p), &json!(e), s).is_none());
        }
        assert!(key(&json!("cat"), &json!("1"), &Value::Null, 512).is_none());
        let file = std::fs::File::options()
            .write(true)
            .open(folder(t.path()).join(format!("{k}.json")))
            .unwrap();
        file.set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::SystemTime::now() - Duration::from_secs(TTL + 1)),
        )
        .unwrap();
        assert!(load(t.path(), &json!("cat"), &json!("1"), &json!(12.0), 512).is_none());
    }
    #[tokio::test]
    async fn large_sdk_file_is_normalized_without_another_lightroom_call() {
        let t = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: t.path().join("state"),
        };
        paths.init().unwrap();
        prepare(&paths).unwrap();
        let file = paths
            .root
            .join("artifacts/sdk-previews")
            .join(format!("{}.jpg", uuid::Uuid::new_v4()));
        let mut bytes = Vec::new();
        JpegEncoder::new(&mut bytes)
            .encode_image(&image::RgbImage::new(4096, 2048))
            .unwrap();
        crate::config::atomic_write(&file, &bytes).unwrap();
        let result=response(paths.clone(),json!("cat"),json!({"photo_ref":"1","width":4096,"height":2048,"source":"thumbnail","freshness":"unverified","image_file":file}),512).await.unwrap();
        assert_eq!(result["width"], 512);
        assert_eq!(result["height"], 256);
        assert!(result.get("image_file").is_none());
        assert_eq!(result["source"], "thumbnail");
        assert_eq!(result["freshness"], "unverified");
        assert!(file.exists());
        let outside = t.path().join("outside.jpg");
        std::fs::write(&outside, &bytes).unwrap();
        assert!(
            response(paths, json!("cat"), json!({"image_file":outside}), 512)
                .await
                .is_err()
        );
        assert!(outside.exists());
    }
    #[test]
    fn oversized_valid_pixels_resize_with_profile_preserved() {
        let p = image::RgbImage::new(4096, 2048);
        let icc = moxcms::ColorProfile::new_srgb().encode().unwrap();
        let jpeg = encode(&p, Some(icc.clone()), 512).unwrap();
        let (p, profile) = crate::contact_sheet::decode_profiled(&jpeg).unwrap();
        assert_eq!(p.dimensions(), (512, 256));
        assert_eq!(profile, Some(icc));
    }
    #[tokio::test]
    async fn inline_previews_never_exceed_the_requested_size() {
        let t = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: t.path().join("state"),
        };
        paths.init().unwrap();
        prepare(&paths).unwrap();
        let icc = moxcms::ColorProfile::new_adobe_rgb().encode().unwrap();
        for ((w, h), expected) in [((756, 504), (512, 341)), ((400, 300), (400, 300))] {
            let input = encode(&image::RgbImage::new(w, h), Some(icc.clone()), 2000).unwrap();
            let value = json!({"photo_ref":"1","width":w,"height":h,"source":"thumbnail",
                "image":{"mime_type":"image/jpeg","data":STANDARD.encode(&input)}});
            let result = response(paths.clone(), json!("cat"), value, 512)
                .await
                .unwrap();
            let out = STANDARD
                .decode(result["image"]["data"].as_str().unwrap())
                .unwrap();
            let (pixels, profile) = crate::contact_sheet::decode_profiled(&out).unwrap();
            assert_eq!(pixels.dimensions(), expected);
            assert_eq!(
                (result["width"].clone(), result["height"].clone()),
                (json!(expected.0), json!(expected.1))
            );
            assert_eq!(profile, Some(icc.clone()));
            if expected == (w, h) {
                assert_eq!(out, input);
            }
        }
    }
}
