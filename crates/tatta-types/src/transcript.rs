use serde::{Deserialize, Serialize};

use crate::clip::WordTimestamp;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
    pub words: Vec<WordTimestamp>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    /// Kode bahasa ISO 639-1 (mis. "id", "en"), jika terdeteksi.
    pub language: Option<String>,
    pub segments: Vec<TranscriptSegment>,
}

impl Transcript {
    /// Teks polos dengan penanda waktu `[mm:ss]` per segmen, untuk prompt AI.
    pub fn to_prompt_text(&self) -> String {
        self.segments
            .iter()
            .map(|s| {
                let secs = s.start_ms / 1000;
                format!("[{:02}:{:02}] {}", secs / 60, secs % 60, s.text.trim())
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_text_has_timestamps() {
        let t = Transcript {
            language: Some("id".into()),
            segments: vec![TranscriptSegment {
                start_ms: 65_000,
                end_ms: 70_000,
                text: " halo ".into(),
                words: vec![],
            }],
        };
        assert_eq!(t.to_prompt_text(), "[01:05] halo");
    }
}
