use serde::{Deserialize, Serialize};
use thiserror::Error;

pub type TattaResult<T> = Result<T, TattaError>;

/// Error lintas-batas (Tauri IPC / HTTP), sehingga `Serialize` dan hanya membawa string.
#[derive(Debug, Clone, Error, Serialize, Deserialize)]
#[serde(tag = "kind", content = "message", rename_all = "snake_case")]
pub enum TattaError {
    #[error("input tidak valid: {0}")]
    InvalidInput(String),
    #[error("klip tidak valid: {0}")]
    InvalidClip(String),
    #[error("binary eksternal bermasalah: {0}")]
    ExternalTool(String),
    #[error("provider AI: {0}")]
    Ai(String),
    #[error("I/O: {0}")]
    Io(String),
    #[error("dibatalkan")]
    Cancelled,
}

impl From<std::io::Error> for TattaError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}
