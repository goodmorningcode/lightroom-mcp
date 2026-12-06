//! Bounded Lightroom previews, private artifacts, one composited MCP image.
use crate::{
    config::{self, check_mailbox_file, ephemeral_json, private_dir},
    jobs::Jobs,
    now,
};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use font8x8::UnicodeFonts;
use image::{
    DynamicImage, ImageDecoder, ImageEncoder, Limits, Rgb, RgbImage,
    codecs::jpeg::{JpegDecoder, JpegEncoder},
    imageops,
};
use serde_json::{Value, json};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};
const MAX_JPEG: u64 = 3_500_000;
/// Sheet membership stays valid for a whole editing task.
const LIFETIME: u64 = 3600;
fn slots() -> &'static Arc<tokio::sync::Semaphore> {
    static S: OnceLock<Arc<tokio::sync::Semaphore>> = OnceLock::new();
    S.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(2)))
}
fn id(value: &str) -> Result<&str> {
    ensure!(
        uuid::Uuid::parse_str(value).is_ok() && value.len() == 36,
        "Invalid sheet ID"
    );
    Ok(value)
}
pub(crate) fn checked_file(path: &Path, root: &Path) -> Result<()> {
    ensure!(path.starts_with(root), "Artifact outside private state");
    let mut parent = path.parent();
    while let Some(dir) = parent {
        config::check_private(dir, true)?;
        if dir == root {
            break;
        }
        parent = dir.parent();
    }
    check_mailbox_file(path, root)
}
pub(crate) fn read_json(path: &Path, root: &Path) -> Result<Value> {
    checked_file(path, root)?;
    ensure!(
        std::fs::metadata(path)?.len() <= crate::rpc::MAX_FRAME as u64,
        "Sheet metadata too large"
    );
    Ok(serde_json::from_slice(&std::fs::read(path)?)?)
}
pub(crate) struct PageArtifacts {
    pub(crate) folder: PathBuf,
    pub(crate) paths: crate::config::Paths,
    pub(crate) operation: String,
}
impl Drop for PageArtifacts {
    fn drop(&mut self) {
        // A timeout can leave Lightroom still producing artifacts. Keep its directory
        // until the retained receipt proves completion or stale cleanup sees no claim.
        let receipt = self
            .paths
            .spool("responses")
            .join(format!("{}.json", self.operation));
        let busy = ["requests", "running"].iter().any(|kind| {
            self.paths
                .spool(kind)
                .join(format!("{}.json", self.operation))
                .exists()
        });
        if receipt.exists() || !busy {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }
}
fn cleanup(jobs: &Jobs, root: &Path) -> Result<()> {
    for entry in std::fs::read_dir(root)? {
        let entry = entry?;
        if id(&entry.file_name().to_string_lossy()).is_err() {
            continue;
        }
        let metadata = std::fs::symlink_metadata(entry.path())?;
        if !metadata.is_dir() || config::is_link(&metadata) {
            continue;
        }
        let age = metadata.modified()?.elapsed().unwrap_or_default().as_secs();
        if age < 86400 {
            continue;
        }
        let mut busy = false;
        for child in std::fs::read_dir(entry.path())? {
            let name = child?.file_name().to_string_lossy().to_string();
            if id(&name).is_ok()
                && ["requests", "running"]
                    .iter()
                    .any(|kind| jobs.paths.spool(kind).join(format!("{name}.json")).exists())
            {
                busy = true;
                break;
            }
        }
        if !busy {
            std::fs::remove_dir_all(entry.path())?;
        }
    }
    Ok(())
}
pub async fn create(jobs: &Jobs, args: Value) -> Result<Value> {
    let permit = slots()
        .clone()
        .try_acquire_owned()
        .context("BUSY: two contact sheets are already being generated")?;
    let root = jobs.paths.root.join("artifacts/contact-sheets");
    private_dir(&root)?;
    cleanup(jobs, &root)?;
    let sheet_id = match args["sheet_id"].as_str() {
        Some(value) => id(value)?.to_owned(),
        None => uuid::Uuid::new_v4().to_string(),
    };
    let sheet = root.join(&sheet_id);
    let membership = sheet.join("selection.json");
    let frozen = if args.get("sheet_id").is_some() {
        ensure!(
            args.get("photo_refs").is_none() && args.get("use_selection").is_none(),
            "Continue with sheet_id only, without changing membership"
        );
        read_json(&membership, &jobs.paths.root)?
    } else {
        ensure!(
            (args["use_selection"] == true) ^ args.get("photo_refs").is_some(),
            "Provide photo_refs or use_selection=true, never both"
        );
        private_dir(&sheet)?;
        let mut input = json!({"catalog_id":args["catalog_id"]});
        for key in ["photo_refs", "use_selection"] {
            if let Some(v) = args.get(key) {
                input[key] = v.clone();
            }
        }
        let mut frozen = jobs.bridge.call("_sheet_members", input).await?;
        frozen["expires_at"] = json!(now() + LIFETIME);
        frozen["page_size"] = json!(args["page_size"].as_u64().unwrap_or(24));
        ensure!(
            serde_json::to_vec(&frozen)?.len() <= crate::rpc::MAX_FRAME,
            "Sheet membership too large"
        );
        // Expires in an hour and backs no write; if lost, the sheet is simply re-created.
        ephemeral_json(&membership, &frozen)?;
        frozen
    };
    ensure!(
        frozen["catalog_id"] == args["catalog_id"],
        "CATALOG_CHANGED: contact sheet belongs to another catalog"
    );
    ensure!(
        frozen["expires_at"].as_u64().is_some_and(|n| n >= now()),
        "SHEET_EXPIRED: create a new contact sheet"
    );
    let all = frozen["photo_refs"]
        .as_array()
        .context("Invalid sheet membership")?;
    ensure!(
        !all.is_empty() && all.len() <= 10000,
        "Invalid membership count"
    );
    // Continuing a sheet keeps the page size it was created with.
    let size = args["page_size"]
        .as_u64()
        .or(frozen["page_size"].as_u64())
        .unwrap_or(24) as usize;
    let page = args["page"].as_u64().unwrap_or(0) as usize;
    ensure!((1..=36).contains(&size), "Invalid page size");
    let start = page.checked_mul(size).context("Page overflow")?;
    ensure!(start < all.len(), "Page is outside sheet membership");
    let refs = all[start..(start + size).min(all.len())].to_vec();
    let request_id = uuid::Uuid::new_v4().to_string();
    let folder = sheet.join(&request_id);
    private_dir(&folder)?;
    let artifacts = PageArtifacts {
        folder: folder.clone(),
        paths: jobs.paths.clone(),
        operation: request_id.clone(),
    };
    let mode = args["preview_mode"].as_str().unwrap_or("auto");
    let input = json!({"catalog_id":args["catalog_id"],"sheet_id":sheet_id,"request_id":request_id,"photo_refs":refs,"preview_mode":mode});
    let thumbnails =
        crate::preview_cache::race_call_id(jobs, &request_id, "_sheet_thumbnails", input, 90)
            .await?;
    let state_root = jobs.paths.root.clone();
    let detail = args["detail"] == true;
    let settings = args;
    let mut result = tokio::task::spawn_blocking(move || {
        // Hold both the concurrency permit and cleanup guard until decoding finishes.
        let _permit = permit;
        let _artifacts = artifacts;
        compose(&state_root, &folder, &refs, thumbnails, &settings)
    })
    .await??;
    public_cells(&mut result, detail);
    result["sheet_id"] = json!(sheet_id);
    result["page"] = json!(page);
    result["total_pages"] = json!(all.len().div_ceil(size));
    result["total_photos"] = json!(all.len());
    result["expires_at"] = frozen["expires_at"].clone();
    Ok(result)
}
/// Cells carry reference, filename and failures; freshness and a shared
/// source are reported once for the sheet. detail=true keeps diagnostics.
fn public_cells(result: &mut Value, detail: bool) {
    result["freshness"] = json!("unverified");
    if detail {
        return;
    }
    let Some(cells) = result["cells"].as_array_mut() else {
        return;
    };
    for cell in cells.iter_mut() {
        crate::preview_cache::trim(cell, false);
        if let Some(map) = cell.as_object_mut() {
            for key in [
                "number",
                "rating",
                "flag",
                "width",
                "height",
                "facts",
                "freshness",
            ] {
                map.remove(key);
            }
            if map.get("status") == Some(&json!("ok")) {
                map.remove("status");
            }
        }
    }
    let sources = cells
        .iter()
        .filter_map(|c| c["source"].as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let shared = (sources.len() == 1)
        .then(|| sources.into_iter().next().map(str::to_owned))
        .flatten();
    if let Some(source) = shared {
        for cell in cells.iter_mut() {
            if let Some(map) = cell.as_object_mut() {
                map.remove("source");
            }
        }
        result["source"] = json!(source);
    }
    if let Some(map) = result.as_object_mut() {
        map.remove("shared_color_profile_preserved");
        map.remove("bytes");
        if map.get("color_converted_cells") == Some(&json!(0)) {
            map.remove("color_converted_cells");
        }
    }
}
fn read_preview(path: &Path, root: &Path) -> Result<(Vec<u8>, RgbImage, Option<Vec<u8>>)> {
    checked_file(path, root)?;
    ensure!(
        std::fs::metadata(path)?.len() <= crate::thumbnail::MAX_INPUT,
        "Thumbnail encoded size exceeds limit"
    );
    let bytes = std::fs::read(path)?;
    let (pixels, profile) = decode_profiled(&bytes)?;
    Ok((bytes, pixels, profile))
}
#[cfg(test)]
pub(crate) fn decode_bytes(bytes: &[u8]) -> Result<RgbImage> {
    Ok(decode_profiled(bytes)?.0)
}
pub(crate) fn decode_profiled(bytes: &[u8]) -> Result<(RgbImage, Option<Vec<u8>>)> {
    ensure!(
        bytes.len() as u64 <= crate::thumbnail::MAX_INPUT,
        "Preview encoded size exceeds limit"
    );
    let mut decoder = JpegDecoder::new(Cursor::new(bytes))?;
    let dimensions = decoder.dimensions();
    ensure!(
        dimensions.0 > 0
            && dimensions.1 > 0
            && dimensions.0 <= 16384
            && dimensions.1 <= 16384
            && u64::from(dimensions.0) * u64::from(dimensions.1) <= crate::thumbnail::MAX_PIXELS,
        "Thumbnail dimensions exceed limit"
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(384 * 1024 * 1024);
    limits.reserve(decoder.total_bytes())?;
    decoder.set_limits(limits)?;
    let profile = decoder.icc_profile()?;
    ensure!(
        profile.as_ref().is_none_or(|p| p.len() <= 64 * 1024),
        "ICC profile exceeds limit"
    );
    Ok((DynamicImage::from_decoder(decoder)?.into_rgb8(), profile))
}
/// A JPEG has one profile: preserve matching inputs, otherwise use sRGB.
pub(crate) fn output_profile<'a>(
    profiles: impl Iterator<Item = &'a Option<Vec<u8>>>,
) -> Result<(Option<Vec<u8>>, bool)> {
    let mut profiles = profiles;
    let common = profiles.next().cloned().flatten();
    let mixed = profiles.any(|profile| *profile != common);
    Ok((
        if mixed {
            Some(moxcms::ColorProfile::new_srgb().encode()?)
        } else {
            common
        },
        mixed,
    ))
}
pub(crate) fn convert_profile(
    pixels: RgbImage,
    profile: Option<Vec<u8>>,
    mixed: bool,
) -> Result<RgbImage> {
    if mixed && let Some(profile) = profile {
        return crate::preview_cache::to_srgb(
            &pixels,
            &moxcms::ColorProfile::new_from_slice(&profile)?,
        );
    }
    Ok(pixels)
}
pub(crate) fn text(canvas: &mut RgbImage, x: u32, y: u32, value: &str, width: u32) {
    let scale = 2;
    let max = (width / (8 * scale)) as usize;
    for (i, ch) in value.chars().take(max).enumerate() {
        let glyph = font8x8::BASIC_FONTS
            .get(ch)
            .or_else(|| font8x8::LATIN_FONTS.get(ch))
            .unwrap_or_else(|| font8x8::BASIC_FONTS.get('?').unwrap());
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..8 {
                if bits & (1 << col) != 0 {
                    for dx in 0..scale {
                        for dy in 0..scale {
                            let px = x + i as u32 * 8 * scale + col * scale + dx;
                            let py = y + row as u32 * scale + dy;
                            if px < canvas.width() && py < canvas.height() {
                                canvas.put_pixel(px, py, Rgb([225, 225, 225]));
                            }
                        }
                    }
                }
            }
        }
    }
}
fn compose(
    root: &Path,
    folder: &Path,
    refs: &[Value],
    mut manifest: Value,
    args: &Value,
) -> Result<Value> {
    let cells = manifest["cells"]
        .as_array_mut()
        .context("Missing thumbnail cells")?;
    ensure!(
        !refs.is_empty() && refs.len() <= 36 && cells.len() == refs.len(),
        "Invalid thumbnail count"
    );
    let columns = args["columns"].as_u64().unwrap_or(4) as u32;
    ensure!((2..=6).contains(&columns), "Invalid column count");
    let rows = (cells.len() as u32).div_ceil(columns);
    let gap = 20;
    let cell_width = (2560 - gap * (columns + 1)) / columns;
    let image_height = (cell_width * 3 / 4).min((4096 - gap * (rows + 1)) / rows - 64);
    let cell_height = image_height + 64;
    let height = rows * cell_height + (rows + 1) * gap;
    let mut canvas = RgbImage::from_pixel(2560, height, Rgb([28, 28, 28]));
    // Read/decode each input once and retain only panel-sized pixels. Keeping
    // full SDK JPEGs or full-resolution pixels for all 36 cells is unbounded.
    let mut frames = Vec::new();
    for (i, cell) in cells.iter_mut().enumerate() {
        ensure!(
            cell["number"].as_u64() == Some(i as u64 + 1) && cell["photo_ref"] == refs[i],
            "Thumbnail identity/order mismatch"
        );
        let decoded = if cell["status"] == "ok" {
            let path = folder.join(format!("{}.jpg", i + 1));
            (|| -> Result<_> {
                let (bytes, pixels, profile) = read_preview(&path, root)?;
                if cell["source"] != "cache" {
                    // Cache resizing/encoding is best-effort background work.
                    crate::thumbnail::save_async(root, &args["catalog_id"], cell, 512, bytes);
                }
                let ratio = (cell_width as f64 / pixels.width() as f64)
                    .min(image_height as f64 / pixels.height() as f64);
                let panel = imageops::resize(
                    &pixels,
                    (pixels.width() as f64 * ratio).floor().max(1.0) as u32,
                    (pixels.height() as f64 * ratio).floor().max(1.0) as u32,
                    imageops::FilterType::Triangle,
                );
                Ok(Some((panel, profile)))
            })()
        } else {
            Ok(None)
        };
        match decoded {
            Ok(frame) => frames.push(frame),
            Err(e) => {
                cell["status"] = json!("failed");
                cell["error"] = json!(e.to_string());
                frames.push(None);
            }
        }
    }
    let (output_profile, mixed) = output_profile(
        frames
            .iter()
            .filter_map(|frame| frame.as_ref().map(|(_, profile)| profile)),
    )?;
    let mut converted = 0;
    for (i, (cell, frame)) in cells.iter_mut().zip(frames).enumerate() {
        let x = gap + (i as u32 % columns) * (cell_width + gap);
        let y = gap + (i as u32 / columns) * (cell_height + gap);
        if let Some((pixels, profile)) = frame {
            let conversion = mixed && profile.is_some();
            match convert_profile(pixels, profile, mixed) {
                Ok(image) => {
                    converted += usize::from(conversion);
                    imageops::overlay(
                        &mut canvas,
                        &image,
                        (x + (cell_width - image.width()) / 2) as i64,
                        (y + (image_height - image.height()) / 2) as i64,
                    );
                }
                Err(error) => {
                    cell["status"] = json!("failed");
                    cell["error"] = json!(error.to_string());
                }
            }
        }
        if cell["status"] != "ok" {
            text(
                &mut canvas,
                x + 16,
                y + image_height / 2,
                "Preview unavailable",
                cell_width - 32,
            );
        }
        let mut label = format!("{}", i + 1);
        if args["show_filenames"] != false {
            label.push_str("  ");
            label.push_str(cell["filename"].as_str().unwrap_or(""));
        }
        text(&mut canvas, x, y + image_height + 12, &label, cell_width);
        let mut details = String::new();
        if args["show_ratings"] != false {
            details.push_str(&format!("{}*  ", cell["rating"].as_u64().unwrap_or(0)));
        }
        if args["show_flags"] != false {
            details.push_str(match cell["flag"].as_i64() {
                Some(1) => "PICK  ",
                Some(-1) => "REJECT  ",
                _ => "",
            });
        }
        details.push_str(cell["copy_name"].as_str().unwrap_or(""));
        text(&mut canvas, x, y + image_height + 36, &details, cell_width);
    }
    let mut encoded = Vec::new();
    for quality in [85, 70, 55, 40] {
        encoded.clear();
        let mut encoder = JpegEncoder::new_with_quality(&mut encoded, quality);
        if let Some(profile) = &output_profile {
            encoder.set_icc_profile(profile.clone())?;
        }
        encoder.encode_image(&canvas)?;
        if encoded.len() <= MAX_JPEG as usize {
            break;
        }
    }
    ensure!(
        encoded.len() <= MAX_JPEG as usize,
        "Contact sheet exceeds payload limit; use fewer cells"
    );
    Ok(
        json!({"width":canvas.width(),"height":canvas.height(),"bytes":encoded.len(),"cells":cells,"color_converted_cells":converted,"shared_color_profile_preserved":!mixed && output_profile.is_some(),"image":{"mime_type":"image/jpeg","data":STANDARD.encode(encoded)}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let root = t.path().join("state");
        private_dir(&root).unwrap();
        (t, root)
    }
    fn jpeg(path: &Path, w: u32, h: u32) {
        let mut bytes = vec![];
        JpegEncoder::new_with_quality(&mut bytes, 80)
            .encode_image(&RgbImage::from_pixel(w, h, Rgb([120, 50, 30])))
            .unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    #[test]
    fn a_24_cell_sheet_result_stays_small_without_its_image() {
        let cell = |n: usize| {
            json!({"number":n,"photo_ref":format!("{}",4100+n),"filename":format!("DSC{:05}.ARW",n),
                "rating":3,"flag":1,"status":"ok","source":"thumbnail","freshness":"unverified","width":512,"height":341,
                "last_edit_time":781234567.25,"timings_ms":{"thumbnail":38,"decode":4},"bytes":48211,
                "thumbnail_attempts":[{"requested_edge":512,"bytes":48211,"elapsed_ms":38}],"sdk_dimensions":{"width":512,"height":341}})
        };
        let mut result = json!({"width":2048,"height":1365,"bytes":402113,"cells":(1..=24).map(cell).collect::<Vec<_>>(),
            "color_converted_cells":0,"shared_color_profile_preserved":true});
        let before = serde_json::to_vec(&result).unwrap().len();
        public_cells(&mut result, false);
        result["sheet_id"] = json!("5d7c1f2a-8a52-4c62-9f3e-0b1d7d2e4a61");
        for (k, v) in [("page", 0), ("total_pages", 2), ("total_photos", 48)] {
            result[k] = json!(v);
        }
        result["expires_at"] = json!(1_796_000_000u64);
        let after = serde_json::to_vec(&result).unwrap().len();
        println!("24-cell contact sheet without image: before {before} B, after {after} B");
        assert!(after < 1536, "{after}");
        assert_eq!(
            result["cells"][0],
            json!({"photo_ref":"4101","filename":"DSC00001.ARW"})
        );
    }
    #[test]
    fn shared_icc_is_preserved_without_conversion_and_mixed_icc_is_normalized() {
        let (_t, root) = fixture();
        let adobe = moxcms::ColorProfile::new_adobe_rgb().encode().unwrap();
        let srgb = moxcms::ColorProfile::new_srgb().encode().unwrap();
        let make = |n, profile: Vec<u8>| {
            let mut bytes = Vec::new();
            let mut encoder = JpegEncoder::new_with_quality(&mut bytes, 90);
            encoder.set_icc_profile(profile).unwrap();
            encoder
                .encode_image(&RgbImage::from_pixel(100, 60, Rgb([90, 140, 180])))
                .unwrap();
            std::fs::write(root.join(format!("{n}.jpg")), bytes).unwrap();
        };
        let refs = vec![json!("catalog:1"), json!("catalog:2")];
        let manifest = json!({"cells":[{"number":1,"photo_ref":"catalog:1","status":"ok"},{"number":2,"photo_ref":"catalog:2","status":"ok"}]});
        make(1, adobe.clone());
        make(2, adobe.clone());
        let result = compose(&root, &root, &refs, manifest.clone(), &json!({"columns":2})).unwrap();
        assert_eq!(result["color_converted_cells"], 0);
        assert_eq!(result["shared_color_profile_preserved"], true);
        let bytes = STANDARD
            .decode(result["image"]["data"].as_str().unwrap())
            .unwrap();
        assert_eq!(
            JpegDecoder::new(Cursor::new(bytes))
                .unwrap()
                .icc_profile()
                .unwrap(),
            Some(adobe)
        );
        make(2, srgb.clone());
        let result = compose(&root, &root, &refs, manifest, &json!({"columns":2})).unwrap();
        assert_eq!(result["color_converted_cells"], 2);
        assert_eq!(result["shared_color_profile_preserved"], false);
        let bytes = STANDARD
            .decode(result["image"]["data"].as_str().unwrap())
            .unwrap();
        let mut actual = JpegDecoder::new(Cursor::new(bytes))
            .unwrap()
            .icc_profile()
            .unwrap()
            .unwrap();
        // ICC serialization stamps its creation time; compare the profile
        // definition independently of the wall clock crossed during encoding.
        actual[24..36].copy_from_slice(&srgb[24..36]);
        assert_eq!(actual, srgb);
    }
    #[test]
    fn largest_grid_and_long_membership_remain_bounded() {
        let (_t, root) = fixture();
        let refs = (0..36)
            .map(|i| json!(format!("catalog:{i}")))
            .collect::<Vec<_>>();
        let cells = refs
            .iter()
            .enumerate()
            .map(|(i, r)| json!({"number":i+1,"photo_ref":r,"status":"failed"}))
            .collect::<Vec<_>>();
        let result = compose(
            &root,
            &root,
            &refs,
            json!({"cells":cells}),
            &json!({"columns":2}),
        )
        .unwrap();
        assert!(result["height"].as_u64().unwrap() <= 4096);
        let path = root.join("selection.json");
        let value = json!({"photo_refs":vec!["a".repeat(250);10000]});
        config::atomic_json(&path, &value).unwrap();
        assert_eq!(read_json(&path, &root).unwrap(), value);
    }
    #[test]
    fn grid_is_bounded_preserves_mapping_and_marks_missing_cells() {
        let (_t, root) = fixture();
        let folder = root.join("page");
        private_dir(&folder).unwrap();
        jpeg(&folder.join("1.jpg"), 512, 128);
        let refs = vec![json!("catalog:1"), json!("catalog:2")];
        let result=compose(&root,&folder,&refs,json!({"cells":[{"number":1,"photo_ref":"catalog:1","filename":"panorama.jpg","status":"ok"},{"number":2,"photo_ref":"catalog:2","status":"ok"}]}),&json!({"columns":2})).unwrap();
        assert_eq!(result["cells"][0]["status"], "ok");
        assert_eq!(result["cells"][1]["status"], "failed");
        assert!(result["height"].as_u64().unwrap() <= 4096);
        assert!(result["bytes"].as_u64().unwrap() <= MAX_JPEG);
        let bytes = STANDARD
            .decode(result["image"]["data"].as_str().unwrap())
            .unwrap();
        let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).unwrap();
        assert_eq!(image.width(), 2560);
        assert!(compose(&root,&folder,&refs,json!({"cells":[{"number":1,"photo_ref":"wrong","status":"failed"},{"number":2,"photo_ref":"catalog:2","status":"failed"}]}),&json!({})).is_err());
    }
    #[test]
    fn invalid_and_oversized_previews_are_rejected_before_compositing() {
        let (_t, root) = fixture();
        let p = root.join("1.jpg");
        std::fs::write(&p, b"not JPEG").unwrap();
        assert!(read_preview(&p, &root).is_err());
        jpeg(&p, 2001, 1);
        assert!(read_preview(&p, &root).is_ok());
        jpeg(&p, 16385, 1);
        assert!(read_preview(&p, &root).is_err());
        std::fs::write(&p, vec![0; crate::thumbnail::MAX_INPUT as usize + 1]).unwrap();
        assert!(read_preview(&p, &root).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn symlink_previews_and_parent_directories_are_rejected() {
        let (_t, root) = fixture();
        let real = root.join("real.jpg");
        jpeg(&real, 8, 8);
        let link = root.join("1.jpg");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(read_preview(&link, &root).is_err());
        let folder = root.join("page");
        private_dir(&folder).unwrap();
        jpeg(&folder.join("1.jpg"), 8, 8);
        let alias = root.join("alias");
        std::os::unix::fs::symlink(&folder, &alias).unwrap();
        assert!(read_preview(&alias.join("1.jpg"), &root).is_err());
    }
}
