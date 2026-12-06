//! Local review plans use the existing durable job store and mailbox operation IDs.
use crate::{
    jobs::{Item, Job, Jobs},
    now,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::HashMap;
impl Jobs {
    pub async fn photo_decisions(&self, args: Value) -> Result<Value> {
        if args["dry_run"] == false {
            ensure!(
                args.get("decisions").is_none() && args.get("allow_partial").is_none(),
                "Apply the stored plan without new decisions or allow_partial"
            );
            let id = args["job_id"]
                .as_str()
                .context("job_id is required to apply a reviewed plan")?;
            let hash = args["plan_hash"]
                .as_str()
                .context("plan_hash is required")?;
            return Ok(self
                .store
                .approve_decisions(
                    id,
                    hash,
                    args["catalog_id"]
                        .as_str()
                        .context("catalog_id is required")?,
                )
                .await?
                .public());
        }
        ensure!(
            args.get("job_id").is_none() && args.get("plan_hash").is_none(),
            "A dry run creates a new plan; omit job_id and plan_hash"
        );
        let decisions = args
            .get("decisions")
            .context("decisions is required for dry run")?;
        let plan=self.bridge.call("_plan_decisions",json!({"catalog_id":args["catalog_id"],"decisions":decisions,"allow_partial":args["allow_partial"].as_bool().unwrap_or(false)})).await?;
        let operation_id = uuid::Uuid::new_v4().to_string();
        let items = plan["unique"]
            .as_array()
            .context("Invalid decision plan")?
            .iter()
            .map(|row| {
                Ok(Item {
                    photo_ref: row["photo_ref"]
                        .as_str()
                        .context("Missing photo identity")?
                        .into(),
                    expected_settings: None,
                    stage: "pending".into(),
                    operation_id: operation_id.clone(),
                    path: None,
                    sha256: None,
                    bytes: None,
                    session_id: None,
                    asset_id: None,
                    error: None,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let hash = crate::jobs::digest(&plan);
        let job = Job {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "photo_decisions".into(),
            state: "awaiting_approval".into(),
            created_at: now(),
            plan,
            plan_hash: hash,
            approved: false,
            account_id: None,
            platform_binding: None,
            items,
            error: None,
            result: None,
        };
        let public = job.public();
        ensure!(
            serde_json::to_vec(&public)?.len() <= crate::rpc::MAX_FRAME / 4,
            "DECISION_PLAN_TOO_LARGE: use a smaller batch to keep review and verified outcomes inspectable"
        );
        self.store.insert(&job).await?;
        Ok(public)
    }
    pub(crate) async fn run_decisions(&self, j: &mut Job) -> Result<()> {
        ensure!(j.approved, "APPROVAL_REQUIRED");
        ensure!(
            crate::jobs::digest(&j.plan) == j.plan_hash,
            "Stored decision plan changed"
        );
        ensure!(
            !self.store.cancelled(&j.id).await?,
            "CANCELLED: stopped before decisions"
        );
        if j.items.is_empty() {
            finish(j, json!({"items":[]}))?;
            return self.store.save(j).await;
        }
        let operation = j.items[0].operation_id.clone();
        for item in &mut j.items {
            item.stage = "applying".into();
        }
        self.store.save(j).await?;
        let result=self.bridge.call_id(&operation,"_apply_decisions",json!({"catalog_id":j.plan["catalog_id"],"items":j.plan["unique"],"allow_partial":j.plan["allow_partial"]}),900).await?;
        let rows = result["items"]
            .as_array()
            .context("Invalid decisions receipt")?;
        ensure!(rows.len() == j.items.len(), "Incomplete decisions receipt");
        for (item, row) in j.items.iter_mut().zip(rows) {
            ensure!(
                row["photo_ref"] == item.photo_ref,
                "Decision receipt identity mismatch"
            );
            item.stage = row["status"]
                .as_str()
                .context("Missing decision status")?
                .into();
            item.error = row["message"].as_str().map(str::to_owned);
        }
        finish(j, result)?;
        self.store.save(j).await
    }
}

fn finish(j: &mut Job, mut result: Value) -> Result<()> {
    let unique = result["items"]
        .as_array()
        .context("Missing decision outcomes")?;
    let mut by_ref = HashMap::with_capacity(unique.len());
    for outcome in unique {
        if let Some(photo_ref) = outcome["photo_ref"].as_str() {
            by_ref.entry(photo_ref).or_insert(outcome);
        }
    }
    let mut inputs = vec![];
    let mut counts = serde_json::Map::<String, Value>::new();
    let mut partial = false;
    for original in j.plan["items"]
        .as_array()
        .context("Missing input mapping")?
    {
        let mut row = original.clone();
        if let Some(outcome) = original["photo_ref"]
            .as_str()
            .and_then(|photo_ref| by_ref.get(photo_ref))
        {
            for (key, value) in outcome.as_object().context("Invalid outcome")? {
                row[key] = value.clone();
            }
            if original.get("duplicate_of").is_some() {
                row["outcome"] = row["status"].clone();
                row["status"] = json!("skipped");
            }
        }
        let status = row["status"].as_str().unwrap_or("uncertain").to_owned();
        if !["applied", "unchanged", "skipped"].contains(&status.as_str()) {
            partial = true;
        }
        let count = counts.get(&status).and_then(Value::as_u64).unwrap_or(0) + 1;
        counts.insert(status, json!(count));
        inputs.push(row);
    }
    if unique
        .iter()
        .any(|r| !["applied", "unchanged"].contains(&r["status"].as_str().unwrap_or("uncertain")))
    {
        partial = true;
    }
    j.state = if partial { "partial" } else { "completed" }.into();
    result["input_results"] = json!(inputs);
    result["counts"] = json!(counts);
    result["state"] = json!(j.state);
    j.result = Some(result);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn indexed_outcomes_preserve_input_order_aliases_and_first_match() {
        let plan = json!({"items":[
            {"input_index":1,"photo_ref":"c:2","status":"planned"},
            {"input_index":2,"photo_ref":"c:1","status":"planned"},
            {"input_index":3,"photo_ref":"c:2","duplicate_of":1,"status":"skipped"},
            {"input_index":4,"status":"not_found"}
        ]});
        let mut job = Job {
            id: "test".into(),
            kind: "photo_decisions".into(),
            state: "running".into(),
            created_at: 0,
            plan_hash: crate::jobs::digest(&plan),
            plan,
            approved: true,
            account_id: None,
            platform_binding: None,
            items: vec![],
            error: None,
            result: None,
        };
        finish(
            &mut job,
            json!({"items":[
                {"photo_ref":"c:1","status":"unchanged"},
                {"photo_ref":"c:2","status":"applied","actual":{"rating":4}},
                {"photo_ref":"c:2","status":"applied","actual":{"rating":1}},
                {"status":"applied"}
            ]}),
        )
        .unwrap();
        let result = job.result.unwrap();
        let inputs = &result["input_results"];
        assert_eq!(inputs[0]["actual"]["rating"], 4);
        assert_eq!(inputs[1]["status"], "unchanged");
        assert_eq!(inputs[2]["status"], "skipped");
        assert_eq!(inputs[2]["outcome"], "applied");
        assert_eq!(inputs[2]["actual"]["rating"], 4);
        assert_eq!(inputs[3]["status"], "not_found");
        assert_eq!(result["state"], "partial");
    }
    #[test]
    fn outcomes_keep_invalid_inputs_and_actual_values_outside_the_plan_hash() {
        let plan = json!({"items":[{"input_index":1,"photo_ref":"c:1","status":"planned"},{"input_index":2,"input":"missing","status":"not_found"}]});
        let mut j = Job {
            id: "test".into(),
            kind: "photo_decisions".into(),
            state: "running".into(),
            created_at: 0,
            plan_hash: crate::jobs::digest(&plan),
            plan,
            approved: true,
            account_id: None,
            platform_binding: None,
            items: vec![],
            error: None,
            result: None,
        };
        finish(&mut j,json!({"items":[{"photo_ref":"c:1","status":"applied","actual":{"rating":3,"flag":1}}]})).unwrap();
        assert_eq!(j.state, "partial");
        assert_eq!(j.result.as_ref().unwrap()["counts"]["not_found"], 1);
        assert_eq!(
            j.result.as_ref().unwrap()["input_results"][0]["actual"]["rating"],
            3
        );
        assert_eq!(j.plan_hash, crate::jobs::digest(&j.plan));
    }
    #[test]
    fn review_shows_grouped_changes_not_per_photo_rows() {
        let rows = (1..=37)
            .map(|i| json!({"input_index":1,"input":i.to_string(),"photo_ref":i.to_string(),"status":"planned",
                "before":{"rating":0,"flag":0},"after":{"rating":3,"flag":0},"fields":{"rating":true,"flag":false}}))
            .collect::<Vec<_>>();
        let photos = (1..=37).map(|i| i.to_string()).collect::<Vec<_>>();
        let plan = json!({"catalog_id":"c","allow_partial":false,"items":rows,"unique":rows,
            "changes":[{"photos":photos,"status":"planned","before":{"rating":0,"flag":0},"after":{"rating":3,"flag":0}}]});
        let job = Job {
            id: "test".into(),
            kind: "photo_decisions".into(),
            state: "awaiting_approval".into(),
            created_at: 0,
            plan_hash: crate::jobs::digest(&plan),
            plan,
            approved: false,
            account_id: None,
            platform_binding: None,
            items: vec![],
            error: None,
            result: None,
        };
        let public = job.public();
        assert_eq!(
            public["plan"]["changes"][0]["photos"]
                .as_array()
                .unwrap()
                .len(),
            37
        );
        assert!(public["plan"].get("items").is_none() && public.get("items").is_none());
        assert_eq!(public["plan_hash"], crate::jobs::digest(&job.plan));
        assert!(serde_json::to_vec(&public).unwrap().len() < 600);
    }
    #[tokio::test]
    async fn approval_is_bound_to_plan_and_never_requeues_completed_decisions() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::store::Store::new(dir.path().join("state.sqlite")).unwrap();
        let j = Job {
            id: uuid::Uuid::new_v4().to_string(),
            kind: "photo_decisions".into(),
            state: "awaiting_approval".into(),
            created_at: 0,
            plan: json!({"catalog_id":"catalog"}),
            plan_hash: "hash".into(),
            approved: false,
            account_id: None,
            platform_binding: None,
            items: vec![],
            error: None,
            result: None,
        };
        store.insert(&j).await.unwrap();
        assert!(
            store
                .approve_decisions(&j.id, "wrong", "catalog")
                .await
                .is_err()
        );
        assert!(
            store
                .approve_decisions(&j.id, "hash", "other")
                .await
                .is_err()
        );
        let (a, b) = tokio::join!(
            store.approve_decisions(&j.id, "hash", "catalog"),
            store.approve_decisions(&j.id, "hash", "catalog")
        );
        assert_eq!(a.unwrap().state, "queued");
        assert_eq!(b.unwrap().state, "queued");
        let mut done = store.get(&j.id).await.unwrap();
        done.state = "completed".into();
        store.save(&done).await.unwrap();
        assert_eq!(
            store
                .approve_decisions(&j.id, "hash", "catalog")
                .await
                .unwrap()
                .state,
            "completed"
        );
        assert!(store.requeue(&j.id).await.is_err());
    }
}
