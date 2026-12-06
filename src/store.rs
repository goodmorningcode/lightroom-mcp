use crate::jobs::Job;
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
use tokio::sync::Notify;
/// Share one connection; all SQLite work and lock waits stay on blocking workers.
/// The daemon has one job consumer, awakened only after a committed queue change.
#[derive(Clone)]
pub struct Store {
    connection: Arc<Mutex<Connection>>,
    ready: Arc<Notify>,
}
impl Store {
    pub fn new(path: PathBuf) -> Result<Self> {
        let c = Connection::open(&path)?;
        c.busy_timeout(std::time::Duration::from_secs(5))?;
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
        CREATE TABLE IF NOT EXISTS jobs(id TEXT PRIMARY KEY, state TEXT NOT NULL, data TEXT NOT NULL, cancel INTEGER NOT NULL DEFAULT 0, updated INTEGER NOT NULL);
        CREATE INDEX IF NOT EXISTS job_queue ON jobs(state,updated);")?;
        Ok(Self {
            connection: Arc::new(Mutex::new(c)),
            ready: Arc::new(Notify::new()),
        })
    }
    async fn run<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&mut Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let connection = self.connection.clone();
        tokio::task::spawn_blocking(move || {
            let mut c = connection
                .lock()
                .map_err(|_| anyhow::anyhow!("Job database lock poisoned"))?;
            f(&mut c)
        })
        .await?
    }
    pub async fn insert(&self, j: &Job) -> Result<()> {
        let ready = self.ready.clone();
        let j = j.clone();
        self.run(move |c| {
            c.execute(
                "INSERT INTO jobs(id,state,data,updated) VALUES(?1,?2,?3,?4)",
                params![j.id, j.state, serde_json::to_string(&j)?, crate::now()],
            )?;
            // Notify inside the blocking task: its commit survives caller cancellation.
            if j.state == "queued" {
                ready.notify_one();
            }
            Ok(())
        })
        .await
    }
    pub async fn save(&self, j: &Job) -> Result<()> {
        let j = j.clone();
        self.run(move |c| {
            ensure!(
                c.execute(
                    "UPDATE jobs SET state=?2,data=?3,updated=?4 WHERE id=?1",
                    params![j.id, j.state, serde_json::to_string(&j)?, crate::now()]
                )? == 1,
                "Unknown job"
            );
            Ok(())
        })
        .await
    }
    pub async fn get(&self, id: &str) -> Result<Job> {
        let id = id.to_owned();
        self.run(move |c| {
            let s: String = c.query_row("SELECT data FROM jobs WHERE id=?1", [id], |r| r.get(0))?;
            Ok(serde_json::from_str(&s)?)
        })
        .await
    }
    pub async fn list(&self, limit: u64) -> Result<Vec<Job>> {
        self.run(move |c| {
            let mut q = c.prepare("SELECT data FROM jobs ORDER BY updated DESC,id LIMIT ?1")?;
            let rows = q.query_map([limit.min(100)], |r| r.get::<_, String>(0))?;
            let mut out = Vec::new();
            for r in rows {
                out.push(serde_json::from_str(&r?)?);
            }
            Ok(out)
        })
        .await
    }
    pub async fn next(&self) -> Result<Option<Job>> {
        self.run(|c| {
            let s: Option<String> = c
                .query_row(
                    "SELECT data FROM jobs WHERE state='queued' ORDER BY updated,id LIMIT 1",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            s.map(|s| serde_json::from_str(&s).map_err(Into::into))
                .transpose()
        })
        .await
    }
    /// Check persisted work before waiting. notify_one retains a permit if an
    /// insert/approval commits between this query and the await, so none is lost.
    pub async fn next_ready(&self) -> Result<Job> {
        loop {
            if let Some(job) = self.next().await? {
                return Ok(job);
            }
            self.ready.notified().await;
        }
    }
    pub async fn cancelled(&self, id: &str) -> Result<bool> {
        let id = id.to_owned();
        self.run(move |c| {
            Ok(
                c.query_row("SELECT cancel FROM jobs WHERE id=?1", [id], |r| {
                    r.get::<_, i64>(0)
                })? != 0,
            )
        })
        .await
    }
    pub async fn cancel(&self, id: &str) -> Result<()> {
        let id = id.to_owned();
        self.run(move |c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let raw: String =
                tx.query_row("SELECT data FROM jobs WHERE id=?1", [&id], |r| r.get(0))?;
            let mut job: Job = serde_json::from_str(&raw)?;
            if job.state == "awaiting_approval" {
                job.state = "cancelled".into();
                job.error = Some("Cancelled before approval; prepare a new plan.".into());
                tx.execute(
                    "UPDATE jobs SET cancel=1,state=?2,data=?3,updated=?4 WHERE id=?1",
                    params![id, job.state, serde_json::to_string(&job)?, crate::now()],
                )?;
            } else {
                tx.execute("UPDATE jobs SET cancel=1 WHERE id=?1", [id])?;
            }
            tx.commit()?;
            Ok(())
        })
        .await
    }
    pub async fn approve_decisions(&self, id: &str, hash: &str, catalog: &str) -> Result<Job> {
        let (id, hash, catalog) = (id.to_owned(), hash.to_owned(), catalog.to_owned());
        let ready = self.ready.clone();
        self.run(move |c| {
            let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let raw: String =
                tx.query_row("SELECT data FROM jobs WHERE id=?1", [&id], |r| r.get(0))?;
            let mut j: Job = serde_json::from_str(&raw)?;
            ensure!(
                j.kind == "photo_decisions"
                    && j.plan_hash == hash
                    && j.plan["catalog_id"] == catalog,
                "Decision plan/hash/catalog mismatch"
            );
            if j.state == "awaiting_approval" {
                j.approved = true;
                j.state = "queued".into();
                tx.execute(
                    "UPDATE jobs SET state='queued',data=?2,updated=?3 WHERE id=?1",
                    params![id, serde_json::to_string(&j)?, crate::now()],
                )?;
            } else {
                ensure!(
                    j.approved,
                    "Plan was cancelled before approval; prepare a new plan"
                );
            }
            tx.commit()?;
            if j.state == "queued" {
                ready.notify_one();
            }
            Ok(j)
        })
        .await
    }
    pub async fn requeue(&self, id: &str) -> Result<Job> {
        let id = id.to_owned();
        let ready = self.ready.clone();
        self.run(move|c|{
            let tx=c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let raw:String=tx.query_row("SELECT data FROM jobs WHERE id=?1",[&id],|r|r.get(0))?;
            let mut j:Job=serde_json::from_str(&raw)?;
            ensure!(j.kind=="export","Only export jobs support retry; inspect decision receipts and prepare a new reviewed plan");
            ensure!(["paused","failed","unknown","cancelled"].contains(&j.state.as_str()),"Only paused/failed/unknown/cancelled jobs can be retried");
            j.state="queued".into();j.error=None;
            tx.execute("UPDATE jobs SET state='queued',data=?2,cancel=0,updated=?3 WHERE id=?1",params![id,serde_json::to_string(&j)?,crate::now()])?;
            tx.commit()?;ready.notify_one();Ok(j)
        }).await
    }
    /// After daemon death, leave jobs paused for an explicit retry; no writes are replayed automatically.
    pub async fn recover_startup(&self) -> Result<()> {
        self.run(|c|{
            let mut q=c.prepare("SELECT data FROM jobs WHERE state='running'")?;
            let rows=q.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
            drop(q);
            for s in rows {let mut j:Job=serde_json::from_str(&s)?;j.state="paused".into();j.error=Some("Companion restarted. Retry resumes existing operation/session IDs; uncertain Lightroom writes are never blindly repeated.".into());c.execute("UPDATE jobs SET state=?2,data=?3 WHERE id=?1",params![j.id,j.state,serde_json::to_string(&j)?])?;}
            Ok(())
        }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    fn job(id: &str, state: &str) -> Job {
        Job {
            id: id.into(),
            kind: "export".into(),
            state: state.into(),
            created_at: 0,
            plan: json!({"catalog_id":"catalog"}),
            plan_hash: "hash".into(),
            approved: true,
            account_id: None,
            platform_binding: None,
            items: vec![],
            error: None,
            result: None,
        }
    }

    async fn receive(store: Store) -> Job {
        tokio::time::timeout(Duration::from_secs(2), store.next_ready())
            .await
            .expect("Committed work must wake the queue")
            .unwrap()
    }

    #[tokio::test]
    async fn queue_wakes_for_insert_approval_and_retry() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("jobs.sqlite")).unwrap();
        let waiting = tokio::spawn(receive(store.clone()));
        store.insert(&job("new", "queued")).await.unwrap();
        let mut first = waiting.await.unwrap();
        assert_eq!(first.id, "new");
        first.state = "completed".into();
        store.save(&first).await.unwrap();

        let mut plan = job("review", "awaiting_approval");
        plan.kind = "photo_decisions".into();
        plan.approved = false;
        store.insert(&plan).await.unwrap();
        let waiting = tokio::spawn(receive(store.clone()));
        store
            .approve_decisions("review", "hash", "catalog")
            .await
            .unwrap();
        let mut accepted = waiting.await.unwrap();
        assert_eq!(accepted.id, "review");
        assert!(accepted.approved);
        accepted.state = "completed".into();
        store.save(&accepted).await.unwrap();

        store.insert(&job("retry", "paused")).await.unwrap();
        store.cancel("retry").await.unwrap();
        let waiting = tokio::spawn(receive(store.clone()));
        store.requeue("retry").await.unwrap();
        assert_eq!(waiting.await.unwrap().id, "retry");
        assert!(!store.cancelled("retry").await.unwrap());
    }

    #[tokio::test]
    async fn restart_reads_persisted_queue_and_preserves_cancelled_work() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("jobs.sqlite");
        let store = Store::new(path.clone()).unwrap();
        store.insert(&job("queued", "queued")).await.unwrap();
        store.insert(&job("interrupted", "running")).await.unwrap();
        store.cancel("interrupted").await.unwrap();
        drop(store);
        let reopened = Store::new(path).unwrap();
        reopened.recover_startup().await.unwrap();
        assert_eq!(receive(reopened.clone()).await.id, "queued");
        assert_eq!(reopened.get("interrupted").await.unwrap().state, "paused");
        assert!(reopened.cancelled("interrupted").await.unwrap());
    }

    #[tokio::test]
    #[allow(clippy::await_holding_lock)] // Intentionally stall a commit to test cancellation.
    async fn a_cancelled_caller_still_notifies_after_its_blocking_commit() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("jobs.sqlite")).unwrap();
        // Hold the database while the insert hands work to the blocking pool.
        let connection = store.connection.clone();
        let guard = connection.lock().unwrap();
        let writer = store.clone();
        let owners = Arc::strong_count(&connection);
        let pending = tokio::spawn(async move { writer.insert(&job("detached", "queued")).await });
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while Arc::strong_count(&connection) == owners {
            assert!(
                tokio::time::Instant::now() < deadline,
                "Insert did not reach the blocking pool"
            );
            tokio::task::yield_now().await;
        }
        pending.abort();
        assert!(pending.await.unwrap_err().is_cancelled());
        drop(guard);
        // Waiting on the notification (not querying first) catches a stranded commit.
        tokio::time::timeout(Duration::from_secs(2), store.ready.notified())
            .await
            .expect("Committed inserts must notify even after client cancellation");
        assert_eq!(receive(store).await.id, "detached");
    }
}
