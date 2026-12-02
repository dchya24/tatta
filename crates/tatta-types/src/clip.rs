use serde::{Deserialize, Serialize};

use crate::error::{TattaError, TattaResult};

/// Kata dengan timestamp dalam milidetik relatif terhadap awal video sumber.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WordTimestamp {
    pub text: String,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// Kandidat klip hasil kurasi AI. Batas waktu masih kasar sampai tahap *Refine*.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipCandidate {
    pub id: String,
    pub title: String,
    pub reason: String,
    /// Skor potensi retensi 0.0–1.0.
    pub score: f32,
    pub start_ms: u64,
    pub end_ms: u64,
}

impl ClipCandidate {
    pub fn duration_ms(&self) -> u64 {
        self.end_ms.saturating_sub(self.start_ms)
    }

    /// Memvalidasi kandidat terhadap durasi sumber dan batas durasi klip.
    pub fn validate(&self, source_duration_ms: u64, min_ms: u64, max_ms: u64) -> TattaResult<()> {
        if self.end_ms <= self.start_ms {
            return Err(TattaError::InvalidClip(format!(
                "{}: end <= start",
                self.id
            )));
        }
        if self.end_ms > source_duration_ms {
            return Err(TattaError::InvalidClip(format!(
                "{}: end melewati durasi video",
                self.id
            )));
        }
        let d = self.duration_ms();
        if d < min_ms || d > max_ms {
            return Err(TattaError::InvalidClip(format!(
                "{}: durasi {d} ms di luar {min_ms}..={max_ms}",
                self.id
            )));
        }
        if !(0.0..=1.0).contains(&self.score) {
            return Err(TattaError::InvalidClip(format!(
                "{}: skor di luar 0..=1",
                self.id
            )));
        }
        Ok(())
    }
}

/// Kotak crop dalam piksel frame sumber.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CropBox {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Titik pada jalur crop; interpolasi dilakukan oleh planner reframe.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CropKeyframe {
    pub t_ms: u64,
    pub crop: CropBox,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(start: u64, end: u64, score: f32) -> ClipCandidate {
        ClipCandidate {
            id: "c1".into(),
            title: "t".into(),
            reason: "r".into(),
            score,
            start_ms: start,
            end_ms: end,
        }
    }

    #[test]
    fn valid_clip_passes() {
        assert!(
            clip(1_000, 31_000, 0.8)
                .validate(60_000, 20_000, 90_000)
                .is_ok()
        );
    }

    #[test]
    fn rejects_bad_ranges() {
        assert!(clip(5_000, 5_000, 0.5).validate(60_000, 1, 90_000).is_err());
        assert!(clip(0, 70_000, 0.5).validate(60_000, 1, 90_000).is_err());
        assert!(
            clip(0, 10_000, 0.5)
                .validate(60_000, 20_000, 90_000)
                .is_err()
        );
        assert!(
            clip(0, 30_000, 1.5)
                .validate(60_000, 20_000, 90_000)
                .is_err()
        );
    }

    #[test]
    fn serde_roundtrip() {
        let c = clip(0, 30_000, 0.9);
        let json = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<ClipCandidate>(&json).unwrap(), c);
    }
}
