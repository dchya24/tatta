//! Penyimpanan status job dan checkpoint per stage agar job bisa dilanjutkan (PRD F-12, §5).
//!
//! Checkpoint menyimpan hasil sebuah stage (JSON) beserta *fingerprint* masukan yang
//! menentukannya. Saat resume, checkpoint hanya dipakai bila fingerprint-nya sama; opsi yang
//! berubah otomatis membatalkan hasil lama.

pub mod sqlite;

use tatta_types::{JobStage, JobStatus, TattaResult};

pub use sqlite::SqliteStore;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub fingerprint: String,
    pub payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRecord {
    pub status: JobStatus,
    pub error: Option<String>,
}

pub trait JobStore: Send + Sync {
    /// Mencatat job sebagai `Running`. `reset = true` menghapus checkpoint lama (job baru).
    fn begin(&self, job_id: &str, input: &str, reset: bool) -> TattaResult<()>;
    fn finish(&self, job_id: &str, status: JobStatus, error: Option<&str>) -> TattaResult<()>;
    fn job(&self, job_id: &str) -> TattaResult<Option<JobRecord>>;
    /// `key` = id klip untuk checkpoint per klip, atau string kosong untuk checkpoint stage.
    fn save(
        &self,
        job_id: &str,
        stage: JobStage,
        key: &str,
        fingerprint: &str,
        payload: &str,
    ) -> TattaResult<()>;
    fn load(&self, job_id: &str, stage: JobStage, key: &str) -> TattaResult<Option<Checkpoint>>;
}

/// Fingerprint deterministik (FNV-1a 64-bit, stabil lintas versi Rust dan platform).
pub fn fingerprint(parts: &[&str]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for b in part.bytes().chain(std::iter::once(0x1f)) {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_is_stable_and_order_sensitive() {
        assert_eq!(fingerprint(&["a", "b"]), fingerprint(&["a", "b"]));
        assert_ne!(fingerprint(&["a", "b"]), fingerprint(&["b", "a"]));
        // Pemisah mencegah "ab"+"c" sama dengan "a"+"bc".
        assert_ne!(fingerprint(&["ab", "c"]), fingerprint(&["a", "bc"]));
        // Nilai tetap: berubah berarti semua checkpoint lama tidak valid.
        assert_eq!(fingerprint(&["tatta"]), "072b084e0d8cb4ee");
        assert_eq!(fingerprint(&[]).len(), 16);
    }
}
