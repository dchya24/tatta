use serde::{Deserialize, Serialize};

pub type JobId = String;

/// Tahap pipeline berurutan (lihat PRD §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStage {
    Ingest,
    Prepare,
    Transcribe,
    Curate,
    Refine,
    Reframe,
    Render,
}

impl JobStage {
    pub const ALL: [JobStage; 7] = [
        Self::Ingest,
        Self::Prepare,
        Self::Transcribe,
        Self::Curate,
        Self::Refine,
        Self::Reframe,
        Self::Render,
    ];

    pub fn next(self) -> Option<Self> {
        Self::ALL
            .iter()
            .position(|s| *s == self)
            .and_then(|i| Self::ALL.get(i + 1).copied())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobProgressEvent {
    pub job_id: JobId,
    pub stage: JobStage,
    /// 0.0–100.0 untuk stage saat ini.
    pub percent: f32,
    pub message: String,
    pub clip_id: Option<String>,
}

/// Tujuan event progres. Diimplementasi oleh Tauri `Channel`, WebSocket, atau CLI.
pub trait ProgressSink: Send + Sync {
    fn emit(&self, event: JobProgressEvent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stages_chain_in_order() {
        let mut s = JobStage::Ingest;
        let mut n = 1;
        while let Some(next) = s.next() {
            s = next;
            n += 1;
        }
        assert_eq!(s, JobStage::Render);
        assert_eq!(n, JobStage::ALL.len());
    }
}
