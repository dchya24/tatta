//! Implementasi `JobStore` dengan SQLite (mode WAL, SQLite dibundel lewat `rusqlite`).

use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};
use tatta_types::{JobStage, JobStatus, TattaError, TattaResult};

use super::{Checkpoint, JobRecord, JobStore};

pub struct SqliteStore {
    conn: Mutex<Connection>,
}

fn db_err(e: rusqlite::Error) -> TattaError {
    TattaError::Io(format!("database: {e}"))
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn stage_name(s: JobStage) -> &'static str {
    match s {
        JobStage::Ingest => "ingest",
        JobStage::Prepare => "prepare",
        JobStage::Transcribe => "transcribe",
        JobStage::Curate => "curate",
        JobStage::Refine => "refine",
        JobStage::Reframe => "reframe",
        JobStage::Render => "render",
    }
}

fn status_name(s: JobStatus) -> &'static str {
    match s {
        JobStatus::Queued => "queued",
        JobStatus::Running => "running",
        JobStatus::Succeeded => "succeeded",
        JobStatus::Failed => "failed",
        JobStatus::Cancelled => "cancelled",
    }
}

fn parse_status(s: &str) -> JobStatus {
    match s {
        "queued" => JobStatus::Queued,
        "succeeded" => JobStatus::Succeeded,
        "failed" => JobStatus::Failed,
        "cancelled" => JobStatus::Cancelled,
        // "running" dan nilai tak dikenal: job terputus dianggap masih berjalan.
        _ => JobStatus::Running,
    }
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS jobs (
    job_id TEXT PRIMARY KEY,
    input TEXT NOT NULL,
    status TEXT NOT NULL,
    error TEXT,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS checkpoints (
    job_id TEXT NOT NULL,
    stage TEXT NOT NULL,
    key TEXT NOT NULL,
    fingerprint TEXT NOT NULL,
    payload TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (job_id, stage, key)
);";

impl SqliteStore {
    pub fn open(path: &Path) -> TattaResult<Self> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path).map_err(db_err)?;
        // `journal_mode` mengembalikan baris, jadi dibaca lewat query.
        conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))
            .map_err(db_err)?;
        Self::init(conn)
    }

    pub fn open_in_memory() -> TattaResult<Self> {
        Self::init(Connection::open_in_memory().map_err(db_err)?)
    }

    fn init(conn: Connection) -> TattaResult<Self> {
        conn.execute_batch(SCHEMA).map_err(db_err)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> TattaResult<MutexGuard<'_, Connection>> {
        self.conn
            .lock()
            .map_err(|_| TattaError::Io("database terkunci rusak".into()))
    }
}

impl JobStore for SqliteStore {
    fn begin(&self, job_id: &str, input: &str, reset: bool) -> TattaResult<()> {
        let mut conn = self.conn()?;
        let tx = conn.transaction().map_err(db_err)?;
        if reset {
            tx.execute("DELETE FROM checkpoints WHERE job_id = ?1", [job_id])
                .map_err(db_err)?;
        }
        tx.execute(
            "INSERT INTO jobs (job_id, input, status, error, updated_at)
             VALUES (?1, ?2, 'running', NULL, ?3)
             ON CONFLICT(job_id) DO UPDATE SET
                input = ?2, status = 'running', error = NULL, updated_at = ?3",
            params![job_id, input, now_secs()],
        )
        .map_err(db_err)?;
        tx.commit().map_err(db_err)
    }

    fn finish(&self, job_id: &str, status: JobStatus, error: Option<&str>) -> TattaResult<()> {
        self.conn()?
            .execute(
                "UPDATE jobs SET status = ?2, error = ?3, updated_at = ?4 WHERE job_id = ?1",
                params![job_id, status_name(status), error, now_secs()],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn job(&self, job_id: &str) -> TattaResult<Option<JobRecord>> {
        self.conn()?
            .query_row(
                "SELECT status, error FROM jobs WHERE job_id = ?1",
                [job_id],
                |r| {
                    Ok(JobRecord {
                        status: parse_status(&r.get::<_, String>(0)?),
                        error: r.get(1)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }

    fn save(
        &self,
        job_id: &str,
        stage: JobStage,
        key: &str,
        fingerprint: &str,
        payload: &str,
    ) -> TattaResult<()> {
        self.conn()?
            .execute(
                "INSERT INTO checkpoints (job_id, stage, key, fingerprint, payload, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(job_id, stage, key) DO UPDATE SET
                    fingerprint = ?4, payload = ?5, updated_at = ?6",
                params![
                    job_id,
                    stage_name(stage),
                    key,
                    fingerprint,
                    payload,
                    now_secs()
                ],
            )
            .map_err(db_err)?;
        Ok(())
    }

    fn load(&self, job_id: &str, stage: JobStage, key: &str) -> TattaResult<Option<Checkpoint>> {
        self.conn()?
            .query_row(
                "SELECT fingerprint, payload FROM checkpoints
                 WHERE job_id = ?1 AND stage = ?2 AND key = ?3",
                params![job_id, stage_name(stage), key],
                |r| {
                    Ok(Checkpoint {
                        fingerprint: r.get(0)?,
                        payload: r.get(1)?,
                    })
                },
            )
            .optional()
            .map_err(db_err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkpoint_roundtrip_and_overwrite() {
        let s = SqliteStore::open_in_memory().unwrap();
        s.begin("j", "in.mp4", true).unwrap();
        assert_eq!(s.load("j", JobStage::Curate, "").unwrap(), None);
        s.save("j", JobStage::Curate, "", "fp1", "[1]").unwrap();
        s.save("j", JobStage::Render, "clip-01", "fpR", "out.mp4")
            .unwrap();
        let c = s.load("j", JobStage::Curate, "").unwrap().unwrap();
        assert_eq!((c.fingerprint.as_str(), c.payload.as_str()), ("fp1", "[1]"));
        s.save("j", JobStage::Curate, "", "fp2", "[2]").unwrap();
        assert_eq!(
            s.load("j", JobStage::Curate, "").unwrap().unwrap().payload,
            "[2]"
        );
        // Kunci berbeda dan job berbeda terpisah.
        assert_eq!(s.load("j", JobStage::Render, "clip-02").unwrap(), None);
        assert_eq!(s.load("lain", JobStage::Curate, "").unwrap(), None);
    }

    #[test]
    fn begin_reset_clears_checkpoints_but_resume_keeps_them() {
        let s = SqliteStore::open_in_memory().unwrap();
        s.begin("j", "in.mp4", true).unwrap();
        s.save("j", JobStage::Prepare, "", "fp", "x").unwrap();
        s.begin("j", "in.mp4", false).unwrap(); // resume
        assert!(s.load("j", JobStage::Prepare, "").unwrap().is_some());
        s.begin("j", "in.mp4", true).unwrap(); // job baru
        assert!(s.load("j", JobStage::Prepare, "").unwrap().is_none());
    }

    #[test]
    fn job_status_lifecycle() {
        let s = SqliteStore::open_in_memory().unwrap();
        assert_eq!(s.job("j").unwrap(), None);
        s.begin("j", "in.mp4", true).unwrap();
        assert_eq!(s.job("j").unwrap().unwrap().status, JobStatus::Running);
        s.finish("j", JobStatus::Failed, Some("boom")).unwrap();
        let r = s.job("j").unwrap().unwrap();
        assert_eq!(
            (r.status, r.error.as_deref()),
            (JobStatus::Failed, Some("boom"))
        );
        s.begin("j", "in.mp4", false).unwrap();
        let r = s.job("j").unwrap().unwrap();
        assert_eq!((r.status, r.error), (JobStatus::Running, None));
    }

    #[test]
    fn persists_across_reopen_on_disk() {
        let dir = std::env::temp_dir().join(format!("tatta-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("job.db");
        {
            let s = SqliteStore::open(&path).unwrap();
            s.begin("j", "in.mp4", true).unwrap();
            s.save("j", JobStage::Transcribe, "", "fp", "{\"a\":1}")
                .unwrap();
        }
        let s = SqliteStore::open(&path).unwrap();
        assert_eq!(
            s.load("j", JobStage::Transcribe, "")
                .unwrap()
                .unwrap()
                .payload,
            "{\"a\":1}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
