use std::path::PathBuf;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tatta_types::{ClipCandidate, JobId, ProgressSink, TattaError, Transcript};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AiError {
    #[error("autentikasi gagal")]
    Auth,
    /// Model tidak ada atau tidak tersedia untuk akun ini (HTTP 404).
    #[error("model tidak tersedia: {0}")]
    ModelUnavailable(String),
    #[error("rate limit, coba lagi dalam {retry_after_secs:?}s")]
    RateLimited { retry_after_secs: Option<u64> },
    #[error("respons tidak valid: {0}")]
    InvalidResponse(String),
    #[error("jaringan: {0}")]
    Network(String),
    #[error("HTTP {status}: {body}")]
    Http { status: u16, body: String },
    /// Backend lokal (mis. whisper.cpp) gagal.
    #[error("backend lokal: {0}")]
    Backend(String),
    #[error("provider tidak mendukung: {0}")]
    Unsupported(String),
}

impl From<AiError> for TattaError {
    fn from(e: AiError) -> Self {
        TattaError::Ai(e.to_string())
    }
}

/// Kapabilitas dideklarasikan eksplisit agar pipeline dapat memilih strategi
/// (video native vs keyframe grid + transkrip). Lihat PRD §6.2.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderCapabilities {
    pub native_video: bool,
    pub native_audio: bool,
    /// Perkiraan batas konteks (token), untuk keputusan chunking.
    pub max_context_tokens: u64,
}

pub struct CurateRequest {
    pub job_id: JobId,
    pub proxy_path: PathBuf,
    pub transcript: Transcript,
    pub source_duration_ms: u64,
    pub clip_count: u32,
    pub min_clip_secs: u32,
    pub max_clip_secs: u32,
    pub language: Option<String>,
    pub extra_instructions: Option<String>,
}

#[async_trait]
pub trait ClipCuratorProvider: Send + Sync {
    fn capabilities(&self) -> ProviderCapabilities;

    async fn curate(
        &self,
        req: CurateRequest,
        progress: &dyn ProgressSink,
    ) -> Result<Vec<ClipCandidate>, AiError>;
}

#[async_trait]
pub trait TranscriptionProvider: Send + Sync {
    async fn transcribe(
        &self,
        job_id: &JobId,
        audio_path: PathBuf,
        language: Option<String>,
        progress: &dyn ProgressSink,
    ) -> Result<Transcript, AiError>;
}
