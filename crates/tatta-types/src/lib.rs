//! Shared DTOs, error types, and event payloads.
//!
//! Crate ini sengaja tidak punya logika bisnis dan tidak bergantung pada framework UI,
//! HTTP, atau runtime async. Semua tipe `Serialize`/`Deserialize` agar dapat melintasi
//! batas Tauri IPC maupun API HTTP.

pub mod clip;
pub mod config;
pub mod error;
pub mod job;
pub mod source;
pub mod transcript;

pub use clip::{ClipCandidate, CropBox, CropKeyframe, WordTimestamp};
pub use config::{
    AiProviderConfig, AppConfig, ExportSettings, ProxyProfile, ReframeMode, SubtitlePreset,
    SubtitleStyle,
};
pub use error::{TattaError, TattaResult};
pub use job::{JobId, JobProgressEvent, JobStage, JobStatus, ProgressSink};
pub use source::SourceVideo;
pub use transcript::{Transcript, TranscriptSegment};
