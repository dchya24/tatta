use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Video sumber hasil inspeksi ffprobe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceVideo {
    pub path: PathBuf,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub has_audio: bool,
}
