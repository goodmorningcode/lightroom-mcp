use crate::{
    bridge::Bridge,
    config::{Config, Paths, authorized_path},
    now,
    store::Store,
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;

#[derive(Clone, Serialize, Deserialize)]
pub struct Item {
    pub photo_ref: String,
    pub expected_settings: Option<Value>,
    pub stage: String,
    pub operation_id: String,
    pub path: Option<PathBuf>,
    pub sha256: Option<String>,
    pub bytes: Option<u64>,
    pub session_id: Option<String>,
    pub asset_id: Option<String>,
    pub error: Option<String>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub kind: String,
    pub state: String,
    pub created_at: u64,
    pub plan: Value,
    pub plan_hash: String,
    #[serde(default)]
    pub result: Option<Value>,
    pub approved: bool,
    pub account_id: Option<String>,
    pub platform_binding: Option<String>,
    pub items: Vec<Item>,
    pub error: Option<String>,
}
impl Job {
    pub fn list_entry(&self) -> Value {
        if self.kind == "photo_decisions" {
            return json!({"job_id":self.id,"kind":self.kind,"state":self.state,"created_at":self.created_at,"approved":self.approved,"photo_count":self.items.len(),"counts":self.result.as_ref().and_then(|r|r.get("counts")),"error":self.error});
        }
        self.public()
    }
    pub fn public(&self) -> Value {
        if self.kind == "photo_decisions" {
            // The review shows photos grouped by identical change; per-photo rows stay internal.
            let plan = match self.plan.get("changes") {
                Some(changes) => {
                    json!({"catalog_id":self.plan["catalog_id"],"allow_partial":self.plan["allow_partial"],"changes":changes})
                }
                None => self.plan.clone(),
            };
            return json!({"job_id":self.id,"kind":self.kind,"state":self.state,"plan_hash":self.plan_hash,"approved":self.approved,"plan":plan,"result":self.result,"error":self.error});
        }
        json!({"job_id":self.id,"kind":self.kind,"state":self.state,"created_at":self.created_at,"plan_hash":self.plan_hash,"approved":self.approved,"account_id":self.account_id,"error":self.error,"destination":self.plan.get("destination_id").or(self.plan.get("destination")),"profile":{"format":self.plan["format"],"quality":self.plan["quality"],"long_edge":self.plan["long_edge"],"strip_gps":self.plan["strip_gps"]},"items":self.items.iter().map(|i|json!({"photo_ref":i.photo_ref,"stage":i.stage,"operation_id":i.operation_id,"artifact_id":i.sha256,"filename":i.path.as_ref().and_then(|p|p.file_name()).and_then(|n|n.to_str()),"export_path":if self.kind=="export"{i.path.as_ref()}else{None},"bytes":i.bytes,"asset_id":i.asset_id,"error":i.error})).collect::<Vec<_>>()})
    }
}
#[derive(Clone)]
pub struct Jobs {
    pub store: Store,
    pub bridge: Bridge,
    pub paths: Paths,
    pub config: Config,
}
pub(crate) fn digest(v: &Value) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(v).expect("JSON is serializable"))
    )
}
impl Jobs {
    pub async fn create(&self, kind: &str, mut plan: Value) -> Result<Value> {
        ensure!(
            kind == "export",
            "UNSUPPORTED_JOB: this MCP supports local exports only"
        );
        let id = uuid::Uuid::new_v4().to_string();
        for (key, default) in [
            ("format", json!("jpeg")),
            ("quality", json!(90)),
            ("strip_gps", json!(true)),
            ("color_space", json!("sRGB")),
            ("on_existing", json!("rename")),
            ("tiff_bit_depth", json!(16)),
        ] {
            if plan.get(key).is_none() {
                plan[key] = default;
            }
        }
        let refs = plan["photo_ids"].as_array().context("Missing photo_ids")?;
        ensure!(
            (1..=1000).contains(&refs.len())
                && refs
                    .iter()
                    .all(|r| r.as_str().is_some_and(|s| !s.is_empty())),
            "Invalid export photo selectors"
        );
        let catalog = plan["catalog_id"].as_str().context("Missing catalog_id")?;
        let mut items = Vec::new();
        let mut seen = std::collections::HashSet::new();
        // Resolve aliases and freeze complete Develop state (detail=true) in bounded reads. The
        // renderer still checks these exact settings before and after export.
        for chunk in refs.chunks(100) {
            let batch = self
                .bridge
                .call(
                    "get_develop_settings",
                    json!({"catalog_id":catalog,"photo_ids":chunk,"detail":true}),
                )
                .await?;
            for (photo_ref, row) in export_states(catalog, chunk, &batch)? {
                if !seen.insert(photo_ref.to_owned()) {
                    continue;
                }
                let settings = if row["status"] == "read" {
                    row["settings"].clone()
                } else {
                    // Bulk settings have a 4 MiB budget. Retry only omitted,
                    // resolved identities, once each; never retry a failed read.
                    let state = self
                        .bridge
                        .call(
                            "get_develop_settings",
                            json!({"catalog_id":catalog,"photo_id":photo_ref,"detail":true}),
                        )
                        .await?;
                    ensure!(
                        state["photo_ref"] == photo_ref && valid_settings(&state["settings"]),
                        "EXPORT_PLAN_FAILED: invalid settings reread for {photo_ref}; no export was queued"
                    );
                    state["settings"].clone()
                };
                items.push(Item {
                    photo_ref: photo_ref.to_owned(),
                    expected_settings: Some(settings),
                    stage: "pending".into(),
                    operation_id: uuid::Uuid::new_v4().to_string(),
                    path: None,
                    sha256: None,
                    bytes: None,
                    session_id: None,
                    asset_id: None,
                    error: None,
                });
            }
        }
        plan["photo_ids"] = json!(items.iter().map(|i| &i.photo_ref).collect::<Vec<_>>());
        let immutable = json!({"plan":plan,"photos":items.iter().map(|i|json!({"photo_ref":i.photo_ref,"settings":i.expected_settings})).collect::<Vec<_>>()});
        let job = Job {
            id,
            kind: "export".into(),
            state: "queued".into(),
            created_at: now(),
            plan,
            plan_hash: digest(&immutable),
            approved: true,
            account_id: None,
            platform_binding: None,
            items,
            error: None,
            result: None,
        };
        self.store.insert(&job).await?;
        Ok(job.public())
    }
    pub async fn run_loop(self) {
        loop {
            match self.store.next_ready().await {
                Ok(mut j) => {
                    j.state = "running".into();
                    if self.store.save(&j).await.is_err() {
                        tracing::error!("Could not claim job");
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                        continue;
                    }
                    if let Err(e) = self.run(&mut j).await {
                        let message = e.to_string();
                        j.state = if message.contains("OUTCOME_UNKNOWN") {
                            "unknown"
                        } else if message.contains("CANCELLED") {
                            "cancelled"
                        } else {
                            "paused"
                        }
                        .into();
                        if let Some(item) = j.items.iter_mut().find(|i| {
                            !["completed", "skipped", "failed"].contains(&i.stage.as_str())
                        }) {
                            item.error = Some(message.clone());
                        }
                        j.error = Some(message);
                        if let Err(e) = self.store.save(&j).await {
                            tracing::error!(error=%e,"Could not checkpoint paused job");
                        }
                    }
                }
                Err(e) => {
                    tracing::error!(error=%e,"Job queue read failed");
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
            }
        }
    }
    async fn check_cancel(&self, j: &Job) -> Result<()> {
        ensure!(
            !self.store.cancelled(&j.id).await?,
            "CANCELLED: stopped between stages; completed exports were not undone"
        );
        Ok(())
    }
    async fn run(&self, j: &mut Job) -> Result<()> {
        if j.kind == "photo_decisions" {
            return self.run_decisions(j).await;
        }
        ensure!(
            j.kind == "export",
            "UNSUPPORTED_JOB: account uploads belong to a separate plugin"
        );
        self.check_cancel(j).await?;
        for index in 0..j.items.len() {
            if ["completed", "skipped", "failed"].contains(&j.items[index].stage.as_str()) {
                continue;
            }
            self.check_cancel(j).await?;
            j.items[index].error = None;
            let raw = j.plan["destination"]
                .as_str()
                .context("Export destination missing")?;
            let folder = authorized_path(raw, &self.config.allowed_roots)?;
            if j.items[index].path.is_none() {
                std::fs::create_dir_all(&folder)?;
                let mut p = json!({"catalog_id":j.plan["catalog_id"],"photo_id":j.items[index].photo_ref,"destination":folder,"expected_settings":j.items[index].expected_settings});
                for k in [
                    "format",
                    "quality",
                    "width",
                    "height",
                    "on_existing",
                    "strip_gps",
                    "color_space",
                    "tiff_bit_depth",
                ] {
                    if let Some(v) = j.plan.get(k) {
                        p[k] = v.clone();
                    }
                }
                j.items[index].stage = "rendering".into();
                self.store.save(j).await?;
                let manifest = self
                    .bridge
                    .call_id(&j.items[index].operation_id, "_render_photo", p, 600)
                    .await?;
                ensure!(
                    manifest["photo_ref"] == j.items[index].photo_ref,
                    "Invalid export receipt photo identity"
                );
                match manifest["status"].as_str() {
                    Some("skipped") => {
                        j.items[index].stage = "skipped".into();
                        self.store.save(j).await?;
                        continue;
                    }
                    Some("rendered") => {}
                    _ => bail!("Invalid export manifest"),
                }
                j.items[index].bytes = Some(
                    manifest["bytes"]
                        .as_u64()
                        .filter(|n| *n > 0)
                        .context("Invalid export receipt byte count")?,
                );
                j.items[index].path = Some(PathBuf::from(
                    manifest["path"].as_str().context("No rendered path")?,
                ));
            }
            let path = j.items[index].path.as_ref().context("No rendered path")?;
            let checked =
                authorized_path(path.to_str().context("Non-UTF8 artifact path")?, &[folder])?;
            let (hash, size) = checksum(checked.clone()).await?;
            ensure!(
                j.items[index]
                    .sha256
                    .as_ref()
                    .is_none_or(|old| *old == hash)
                    && j.items[index].bytes.is_none_or(|old| old == size),
                "ARTIFACT_CHANGED: saved export differs from its receipt/checksum; inspect it before retrying"
            );
            j.items[index].path = Some(checked);
            j.items[index].sha256 = Some(hash);
            j.items[index].bytes = Some(size);
            j.items[index].stage = "completed".into();
            self.store.save(j).await?;
        }
        j.state = "completed".into();
        j.error = None;
        self.store.save(j).await
    }
}
fn valid_settings(settings: &Value) -> bool {
    settings.as_object().is_some_and(|s| !s.is_empty())
}
/// Bind every input to one canonical outcome before accepting any of the batch.
/// A duplicate alias is allowed; a missing, extra or failed outcome is not.
fn export_states<'a>(
    catalog: &str,
    requested: &[Value],
    batch: &'a Value,
) -> Result<Vec<(&'a str, &'a Value)>> {
    let photos = batch["photos"]
        .as_array()
        .context("EXPORT_PLAN_FAILED: missing Develop outcomes")?;
    let inputs = batch["input_results"]
        .as_array()
        .context("EXPORT_PLAN_FAILED: missing Develop input mapping")?;
    ensure!(
        inputs.len() == requested.len() && !photos.is_empty() && photos.len() <= requested.len(),
        "EXPORT_PLAN_FAILED: incomplete Develop read; no export was queued"
    );
    let prefix = format!("{catalog}:");
    let mut seen = std::collections::HashSet::new();
    let mut ordered = Vec::new();
    for (selector, input) in requested.iter().zip(inputs) {
        let index = input["photo_index"]
            .as_u64()
            .and_then(|i| i.checked_sub(1))
            .filter(|i| *i < photos.len() as u64)
            .with_context(|| {
                format!(
                    "EXPORT_PLAN_FAILED: unresolved {selector}: {}",
                    input["message"].as_str().unwrap_or("invalid photo mapping")
                )
            })?;
        let row = &photos[index as usize];
        let reference = row["photo_ref"]
            .as_str()
            .context("EXPORT_PLAN_FAILED: missing canonical photo reference")?;
        ensure!(
            !reference.contains(':') && crate::preview_cache::local_id(&row["photo_ref"]).is_some(),
            "EXPORT_PLAN_FAILED: invalid photo reference"
        );
        let raw = selector
            .as_str()
            .context("EXPORT_PLAN_FAILED: invalid photo selector")?;
        ensure!(
            raw.strip_prefix(&prefix).is_none_or(|id| id == reference)
                && (!raw.bytes().all(|b| b.is_ascii_digit()) || raw == reference),
            "EXPORT_PLAN_FAILED: Develop read returned a different explicit photo for {selector}"
        );
        let duplicate = !seen.insert(reference);
        ensure!(
            input["input"] == *selector
                && input["photo_ref"] == reference
                && input["duplicate"].as_bool().unwrap_or(false) == duplicate
                && input["outcome"] == row["status"]
                && input["status"]
                    == if duplicate {
                        json!("skipped")
                    } else {
                        row["status"].clone()
                    },
            "EXPORT_PLAN_FAILED: inconsistent Develop mapping for {selector}"
        );
        ensure!(
            (row["status"] == "read" && valid_settings(&row["settings"]))
                || (row["status"] == "omitted"
                    && row["settings_omitted"] == true
                    && row["settings"].is_null()),
            "EXPORT_PLAN_FAILED: cannot read {reference}: {}; no export was queued",
            row["message"].as_str().unwrap_or("invalid Develop outcome")
        );
        if !duplicate {
            ordered.push((reference, row));
        }
    }
    ensure!(
        seen.len() == photos.len()
            && batch["state"]
                == if photos.iter().all(|p| p["status"] == "read") {
                    json!("completed")
                } else {
                    json!("partial")
                },
        "EXPORT_PLAN_FAILED: inconsistent Develop batch state"
    );
    Ok(ordered)
}
// Hash local exports on one blocking worker, rather than dispatching each read
// through Tokio's filesystem pool. Retained render receipts still prevent replay.
async fn checksum(path: PathBuf) -> Result<(String, u64)> {
    tokio::task::spawn_blocking(move || {
        use std::io::Read;
        let meta = std::fs::symlink_metadata(&path)?;
        ensure!(
            meta.is_file() && !crate::config::is_link(&meta),
            "Artifact must be a regular file, not a symlink/reparse point"
        );
        let mut file = std::fs::File::open(path)?;
        let mut sha = Sha256::new();
        let mut buffer = vec![0; 128 * 1024];
        let mut total = 0;
        loop {
            let count = file.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            sha.update(&buffer[..count]);
            total += count as u64;
        }
        let after = file.metadata()?;
        ensure!(
            total > 0
                && total == meta.len()
                && after.len() == meta.len()
                && after.modified()? == meta.modified()?,
            "Artifact is empty or changed while hashing"
        );
        Ok((format!("{:x}", sha.finalize()), total))
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (tempfile::TempDir, Jobs) {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: temp.path().join("state"),
        };
        paths.init().unwrap();
        let jobs = Jobs {
            store: Store::new(paths.root.join("jobs.sqlite")).unwrap(),
            bridge: Bridge::new(paths.clone(), 5),
            config: paths.load().unwrap(),
            paths,
        };
        (temp, jobs)
    }
    fn read_batch(args: &Value) -> Value {
        let mut photos = Vec::<Value>::new();
        let mut inputs = Vec::new();
        for selector in args["photo_ids"].as_array().unwrap() {
            let raw = selector.as_str().unwrap();
            // Canonical references are bare local IDs; "catalog:N" is accepted input.
            let reference = if raw == "alias.jpg" {
                "2".to_owned()
            } else {
                raw.trim_start_matches("catalog:").to_owned()
            };
            let index = photos.iter().position(|p| p["photo_ref"] == reference);
            let duplicate = index.is_some();
            let index=index.unwrap_or_else(||{
                photos.push(json!({"photo_ref":reference,"status":"read","settings":{"Exposure2012":0,"MaskGroupBasedCorrections":[{"CorrectionID":reference,"LocalExposure2012":0.5}]}}));photos.len()-1
            });
            let mut input = json!({"input":selector,"photo_ref":reference,"photo_index":index+1,"status":if duplicate{"skipped"}else{"read"},"outcome":"read"});
            // Lua omits false values.
            if duplicate {
                input["duplicate"] = json!(true);
            }
            inputs.push(input);
        }
        json!({"state":"completed","photos":photos,"input_results":inputs})
    }
    fn outcome(batch: &mut Value, index: usize, status: &str) {
        batch["state"] = json!("partial");
        batch["photos"][index]["status"] = json!(status);
        batch["photos"][index]["message"] = json!("Mock settings read unavailable");
        batch["photos"][index]
            .as_object_mut()
            .unwrap()
            .remove("settings");
        if status == "omitted" {
            batch["photos"][index]["settings_omitted"] = json!(true);
        }
        for input in batch["input_results"].as_array_mut().unwrap() {
            if input["photo_index"] == index + 1 {
                input["outcome"] = json!(status);
                if input["duplicate"] != true {
                    input["status"] = json!(status);
                }
            }
        }
    }
    fn responder(
        paths: Paths,
        count: usize,
        mut reply: impl FnMut(&Value) -> Value + Send + 'static,
    ) -> tokio::task::JoinHandle<Vec<Value>> {
        tokio::spawn(async move {
            let mut seen = std::collections::HashSet::new();
            let mut calls = Vec::new();
            let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
            while calls.len() < count {
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "Missing planning call"
                );
                for entry in std::fs::read_dir(paths.spool("requests")).unwrap() {
                    let path = entry.unwrap().path();
                    if path.extension().is_none_or(|e| e != "json") {
                        continue;
                    }
                    let request: Value =
                        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
                    let id = request["id"].as_str().unwrap();
                    if !seen.insert(id.to_owned()) {
                        continue;
                    }
                    assert_eq!(request["action"], "get_develop_settings");
                    let args = &request["params"];
                    let result = reply(args);
                    calls.push(args.clone());
                    crate::config::atomic_json(
                        &paths.spool("responses").join(format!("{id}.json")),
                        &json!({"version":1,"id":id,"ok":true,"result":result}),
                    )
                    .unwrap();
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            calls
        })
    }
    async fn create(jobs: &Jobs, refs: Vec<Value>) -> Result<Value> {
        tokio::time::timeout(std::time::Duration::from_secs(5),jobs.create("export",json!({"catalog_id":"catalog","photo_ids":refs,"destination":jobs.config.allowed_roots[0]}))).await?
    }
    #[tokio::test]
    async fn export_planning_batches_100_selectors_and_deduplicates_across_batches() {
        for count in [100, 205] {
            let (_temp, jobs) = fixture();
            let mut refs = (1..=count)
                .map(|n| json!(format!("catalog:{n}")))
                .collect::<Vec<_>>();
            if count > 100 {
                refs.push(json!("alias.jpg"));
            }
            let lengths = refs.chunks(100).map(|c| c.len()).collect::<Vec<_>>();
            let task = responder(jobs.paths.clone(), lengths.len(), read_batch);
            let result = create(&jobs, refs).await.unwrap();
            let calls = task.await.unwrap();
            assert_eq!(
                calls
                    .iter()
                    .map(|c| c["photo_ids"].as_array().unwrap().len())
                    .collect::<Vec<_>>(),
                lengths
            );
            let job = jobs
                .store
                .get(result["job_id"].as_str().unwrap())
                .await
                .unwrap();
            assert_eq!(job.items.len(), count);
            for (index, item) in job.items.iter().enumerate() {
                assert_eq!(item.photo_ref, format!("{}", index + 1));
                assert_eq!(
                    item.expected_settings.as_ref().unwrap()["MaskGroupBasedCorrections"][0]["CorrectionID"],
                    item.photo_ref
                );
            }
        }
    }
    #[tokio::test]
    async fn export_planning_rereads_each_omitted_canonical_photo_once_in_input_order() {
        let (_temp, jobs) = fixture();
        let task = responder(jobs.paths.clone(), 2, |args| {
            if args.get("photo_ids").is_some() {
                let mut result = read_batch(args);
                outcome(&mut result, 1, "omitted");
                result
            } else {
                assert_eq!(args["photo_id"], "1");
                assert_eq!(args["detail"], true);
                json!({"photo_ref":"1","settings":{"Exposure2012":0.3,"Nested":{"Mask":[1,2,3]}}})
            }
        });
        let result = create(
            &jobs,
            vec![
                json!("2"),
                json!("alias.jpg"),
                json!("1"),
                json!("catalog:1"),
                json!("catalog:3"),
            ],
        )
        .await
        .unwrap();
        let job = jobs
            .store
            .get(result["job_id"].as_str().unwrap())
            .await
            .unwrap();
        assert_eq!(
            job.items
                .iter()
                .map(|i| i.photo_ref.as_str())
                .collect::<Vec<_>>(),
            ["2", "1", "3"]
        );
        assert_eq!(
            job.items[1].expected_settings,
            Some(json!({"Exposure2012":0.3,"Nested":{"Mask":[1,2,3]}}))
        );
        let calls = task.await.unwrap();
        assert_eq!(calls[1]["photo_id"], "1");
        assert_eq!(calls[0]["detail"], true);
    }
    #[tokio::test]
    async fn incomplete_or_invalid_develop_outcomes_never_enqueue_a_partial_export() {
        for case in [
            "missing",
            "failed",
            "settings",
            "foreign",
            "wrong_exact",
            "wrong_numeric",
            "fallback",
        ] {
            let (_temp, jobs) = fixture();
            let task = responder(
                jobs.paths.clone(),
                if case == "fallback" { 2 } else { 1 },
                move |args| {
                    if args.get("photo_id").is_some() {
                        return json!({"photo_ref":"999","settings":{"Exposure2012":0}});
                    }
                    let mut result = read_batch(args);
                    match case {
                        "missing" => {
                            result["input_results"].as_array_mut().unwrap().pop();
                        }
                        "failed" => outcome(&mut result, 0, "failed"),
                        "settings" => result["photos"][0]["settings"] = Value::Null,
                        "foreign" => result["photos"][0]["photo_ref"] = json!("other:1"),
                        "wrong_exact" | "wrong_numeric" => {
                            result["photos"][0]["photo_ref"] = json!("2");
                            result["input_results"][0]["photo_ref"] = json!("2");
                        }
                        "fallback" => outcome(&mut result, 0, "omitted"),
                        _ => unreachable!(),
                    }
                    result
                },
            );
            assert!(
                create(
                    &jobs,
                    vec![json!(if case == "wrong_numeric" {
                        "1"
                    } else {
                        "catalog:1"
                    })]
                )
                .await
                .unwrap_err()
                .to_string()
                .starts_with("EXPORT_PLAN_FAILED:")
            );
            task.await.unwrap();
            assert!(jobs.store.list(20).await.unwrap().is_empty());
        }
        let (_temp, jobs) = fixture();
        let task = responder(jobs.paths.clone(), 2, |args| {
            let mut result = read_batch(args);
            if args["photo_ids"][0] == "catalog:101" {
                outcome(&mut result, 0, "failed");
            }
            result
        });
        assert!(
            create(
                &jobs,
                (1..=101).map(|n| json!(format!("catalog:{n}"))).collect()
            )
            .await
            .is_err()
        );
        task.await.unwrap();
        assert!(jobs.store.list(20).await.unwrap().is_empty());
    }
    #[tokio::test]
    async fn export_resume_reuses_render_receipt_and_checks_retained_artifact_integrity() {
        let (_temp, jobs) = fixture();
        let id = uuid::Uuid::new_v4().to_string();
        let operation = uuid::Uuid::new_v4().to_string();
        let file = jobs.config.allowed_roots[0].join("rendered.jpg");
        let rendered = b"rendered export bytes";
        std::fs::write(&file, rendered).unwrap();
        let item = Item {
            photo_ref: "catalog:1".into(),
            expected_settings: Some(json!({"Exposure2012":0})),
            stage: "rendering".into(),
            operation_id: operation.clone(),
            path: None,
            sha256: None,
            bytes: None,
            session_id: None,
            asset_id: None,
            error: Some("connection lost".into()),
        };
        let job = Job {
            id: id.clone(),
            kind: "export".into(),
            state: "unknown".into(),
            created_at: 0,
            plan: json!({"catalog_id":"catalog","destination":jobs.config.allowed_roots[0],"format":"jpeg"}),
            plan_hash: "original-plan".into(),
            approved: true,
            account_id: None,
            platform_binding: None,
            items: vec![item],
            error: Some("connection lost".into()),
            result: None,
        };
        jobs.store.insert(&job).await.unwrap();
        crate::config::atomic_json(&jobs.paths.spool("responses").join(format!("{operation}.json")),&json!({"version":1,"id":operation,"ok":true,"result":{"status":"rendered","photo_ref":"catalog:1","path":file,"bytes":rendered.len()}})).unwrap();
        let mut resumed = jobs.store.requeue(&id).await.unwrap();
        jobs.run(&mut resumed).await.unwrap();
        let finished = jobs.store.get(&id).await.unwrap();
        assert_eq!(finished.state, "completed");
        assert_eq!(finished.plan_hash, job.plan_hash);
        assert_eq!(finished.items[0].operation_id, operation);
        assert_eq!(
            finished.items[0].expected_settings,
            job.items[0].expected_settings
        );
        assert_eq!(
            finished.items[0].sha256,
            Some(format!("{:x}", Sha256::digest(rendered)))
        );
        assert_eq!(finished.items[0].bytes, Some(rendered.len() as u64));
        assert_eq!(
            std::fs::read_dir(jobs.paths.spool("requests"))
                .unwrap()
                .count(),
            0
        );
        // A legacy checkpoint with a retained path must not complete using a
        // replaced file, even if its size is unchanged. It must not rerender it.
        let mut interrupted = finished;
        interrupted.state = "paused".into();
        interrupted.items[0].stage = "rendered".into();
        jobs.store.save(&interrupted).await.unwrap();
        let changed = b"tampered export bytes";
        assert_eq!(rendered.len(), changed.len());
        std::fs::write(&file, changed).unwrap();
        let mut resumed = jobs.store.requeue(&id).await.unwrap();
        assert!(
            jobs.run(&mut resumed)
                .await
                .unwrap_err()
                .to_string()
                .starts_with("ARTIFACT_CHANGED:")
        );
        assert_eq!(resumed.items[0].operation_id, operation);
        assert_eq!(resumed.items[0].stage, "rendered");
        assert_eq!(std::fs::read(&file).unwrap(), changed);
        assert_eq!(
            std::fs::read_dir(jobs.paths.spool("requests"))
                .unwrap()
                .count(),
            0
        );
    }
    #[tokio::test]
    async fn mcp_refuses_new_and_retained_upload_jobs() {
        let d = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: d.path().join("state"),
        };
        paths.init().unwrap();
        let jobs = Jobs {
            store: Store::new(paths.root.join("state.sqlite")).unwrap(),
            bridge: Bridge::new(paths.clone(), 100),
            config: paths.load().unwrap(),
            paths,
        };
        assert!(
            jobs.create("upload", json!({}))
                .await
                .unwrap_err()
                .to_string()
                .contains("UNSUPPORTED_JOB")
        );
        let mut job = Job {
            id: "old-upload".into(),
            kind: "upload".into(),
            state: "queued".into(),
            created_at: 0,
            plan: json!({}),
            plan_hash: "h".into(),
            approved: true,
            account_id: Some("old-account".into()),
            platform_binding: None,
            items: vec![],
            error: None,
            result: None,
        };
        assert!(
            jobs.run(&mut job)
                .await
                .unwrap_err()
                .to_string()
                .contains("UNSUPPORTED_JOB")
        );
        assert_eq!(job.state, "queued");
    }
    #[test]
    fn plan_hash_is_deterministic() {
        assert_eq!(digest(&json!({"b":2,"a":1})), digest(&json!({"a":1,"b":2})));
        assert_ne!(digest(&json!({"a":1})), digest(&json!({"a":2})));
    }
    #[tokio::test]
    async fn durable_cancel_is_not_overwritten_by_checkpoint() {
        let d = tempfile::tempdir().unwrap();
        let s = Store::new(d.path().join("db")).unwrap();
        let j = Job {
            id: "x".into(),
            kind: "export".into(),
            state: "queued".into(),
            created_at: 0,
            plan: json!({}),
            plan_hash: "h".into(),
            approved: true,
            account_id: None,
            platform_binding: None,
            items: vec![],
            error: None,
            result: None,
        };
        s.insert(&j).await.unwrap();
        s.cancel("x").await.unwrap();
        s.save(&j).await.unwrap();
        assert!(s.cancelled("x").await.unwrap());
    }
}
