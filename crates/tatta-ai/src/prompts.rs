//! System prompt, JSON schema respons, dan parsing/validasi hasil kurasi.

use serde::Deserialize;
use serde_json::{Value, json};
use tatta_types::ClipCandidate;

use crate::provider::{AiError, CurateRequest};

pub const SYSTEM_PROMPT: &str = "\
You are an expert short-form video editor who finds the most engaging moments in long videos \
(podcasts, interviews, livestreams, talks) for TikTok, YouTube Shorts and Instagram Reels.

Rules:
- Pick self-contained moments that make sense without the rest of the video: a clear hook in the \
first seconds, a complete thought, and a satisfying end.
- Start and end on natural speech boundaries. Never cut a sentence or word in half.
- Prefer moments with strong emotion, surprising claims, useful insight, humor, conflict or a \
memorable story. Use both what is said and what is visible (expressions, gestures, slides).
- Clips must not overlap each other.
- Timestamps are seconds from the very start of the video, as decimal numbers.
- Write titles and reasons in the same language as the speech.";

/// Respons terstruktur yang diminta dari model.
pub fn response_schema() -> Value {
    json!({
        "type": "OBJECT",
        "properties": {
            "clips": {
                "type": "ARRAY",
                "items": {
                    "type": "OBJECT",
                    "properties": {
                        "title": {"type": "STRING", "description": "Catchy title, max 70 characters"},
                        "reason": {"type": "STRING", "description": "Why this moment retains viewers"},
                        "score": {"type": "INTEGER", "description": "Retention potential 0-100"},
                        "start_seconds": {"type": "NUMBER"},
                        "end_seconds": {"type": "NUMBER"}
                    },
                    "required": ["title", "reason", "score", "start_seconds", "end_seconds"]
                }
            }
        },
        "required": ["clips"]
    })
}

/// Model sering mengembalikan klip yang tidak valid (timestamp terbalik, tumpang tindih), jadi
/// diminta lebih banyak kandidat dari yang dibutuhkan; `finalize_clips` memilih yang terbaik.
pub const EXTRA_CANDIDATES: u32 = 2;

/// Jumlah klip yang diminta ke model untuk `clip_count` klip akhir.
pub fn requested_clip_count(clip_count: u32) -> u32 {
    clip_count.saturating_add(EXTRA_CANDIDATES)
}

pub fn build_user_prompt(req: &CurateRequest) -> String {
    let mut p = format!(
        "Analyze the attached video (total length {:.1} seconds) and select the {} best, \
         non-overlapping clips, ranked best first.\n\
         Each clip must be between {} and {} seconds long.\n",
        req.source_duration_ms as f64 / 1000.0,
        requested_clip_count(req.clip_count),
        req.min_clip_secs,
        req.max_clip_secs
    );
    if let Some(lang) = &req.language {
        p.push_str(&format!("Spoken language: {lang}.\n"));
    }
    if let Some(extra) = &req.extra_instructions {
        p.push_str(&format!("Additional instructions from the user: {extra}\n"));
    }
    let transcript = req.transcript.to_prompt_text();
    if !transcript.is_empty() {
        p.push_str("\nTranscript with timestamps (use it to align clip boundaries):\n");
        p.push_str(&transcript);
        p.push('\n');
    }
    p
}

#[derive(Debug, Deserialize)]
pub struct RawClip {
    pub title: String,
    pub reason: String,
    pub score: f64,
    pub start_seconds: f64,
    pub end_seconds: f64,
}

#[derive(Debug, Deserialize)]
struct RawResponse {
    clips: Vec<RawClip>,
}

/// Batasan yang dipakai untuk memvalidasi klip.
#[derive(Debug, Clone, Copy)]
pub struct ClipLimits {
    pub source_duration_ms: u64,
    pub clip_count: u32,
    pub min_secs: u32,
    pub max_secs: u32,
}

impl From<&CurateRequest> for ClipLimits {
    fn from(r: &CurateRequest) -> Self {
        Self {
            source_duration_ms: r.source_duration_ms,
            clip_count: r.clip_count,
            min_secs: r.min_clip_secs,
            max_secs: r.max_clip_secs,
        }
    }
}

/// Mem-parsing teks JSON dari model lalu memvalidasi dan merapikan kandidat.
pub fn parse_clips(text: &str, limits: ClipLimits) -> Result<Vec<ClipCandidate>, AiError> {
    let raw: RawResponse = serde_json::from_str(text.trim())
        .map_err(|e| AiError::InvalidResponse(format!("JSON tidak valid: {e}")))?;
    finalize_clips(raw.clips, limits)
}

/// Aturan: end di-clamp ke durasi video; klip di luar batas durasi dibuang; klip yang
/// tumpang-tindih dibuang (skor lebih tinggi menang); hasil diurutkan skor menurun,
/// dipotong sebanyak `clip_count`, lalu diberi id berurutan.
pub fn finalize_clips(raw: Vec<RawClip>, l: ClipLimits) -> Result<Vec<ClipCandidate>, AiError> {
    let min_ms = u64::from(l.min_secs) * 1000;
    let max_ms = u64::from(l.max_secs) * 1000;

    let returned = raw.len();
    let mut valid: Vec<ClipCandidate> = raw
        .into_iter()
        .filter(|c| c.start_seconds.is_finite() && c.end_seconds.is_finite())
        .filter_map(|c| {
            let start_ms = (c.start_seconds.max(0.0) * 1000.0).round() as u64;
            if start_ms >= l.source_duration_ms {
                tracing::warn!(
                    "klip dibuang: mulai di luar durasi video (judul={:?}, start={:.1}s, durasi={:.1}s)",
                    c.title.trim(),
                    c.start_seconds,
                    l.source_duration_ms as f64 / 1000.0
                );
                return None;
            }
            let end_ms =
                ((c.end_seconds.max(0.0) * 1000.0).round() as u64).min(l.source_duration_ms);
            let cand = ClipCandidate {
                id: String::new(),
                title: c.title.trim().to_owned(),
                reason: c.reason.trim().to_owned(),
                score: (c.score / 100.0).clamp(0.0, 1.0) as f32,
                start_ms,
                end_ms,
            };
            match cand.validate(l.source_duration_ms, min_ms, max_ms) {
                Ok(()) => Some(cand),
                Err(e) => {
                    tracing::warn!(
                        "klip dibuang: {e} (judul={:?}, start={:.1}s, end={:.1}s)",
                        c.title.trim(),
                        c.start_seconds,
                        c.end_seconds
                    );
                    None
                }
            }
        })
        .collect();

    valid.sort_by(|a, b| b.score.total_cmp(&a.score));

    let mut kept: Vec<ClipCandidate> = Vec::new();
    for c in valid {
        if kept
            .iter()
            .any(|k| c.start_ms < k.end_ms && k.start_ms < c.end_ms)
        {
            continue;
        }
        kept.push(c);
        if kept.len() as u32 >= l.clip_count {
            break;
        }
    }

    if kept.len() < returned.min(l.clip_count as usize) || returned < l.clip_count as usize {
        tracing::warn!(
            "model mengembalikan {returned} klip, dipakai {} (sisanya tidak valid/tumpang tindih)",
            kept.len()
        );
    }
    if kept.is_empty() {
        return Err(AiError::InvalidResponse(
            "tidak ada klip valid dalam respons model".into(),
        ));
    }
    for (i, c) in kept.iter_mut().enumerate() {
        c.id = format!("clip-{:02}", i + 1);
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> ClipLimits {
        ClipLimits {
            source_duration_ms: 600_000,
            clip_count: 2,
            min_secs: 20,
            max_secs: 90,
        }
    }

    fn raw(score: f64, s: f64, e: f64) -> RawClip {
        RawClip {
            title: " T ".into(),
            reason: "R".into(),
            score,
            start_seconds: s,
            end_seconds: e,
        }
    }

    #[test]
    fn sorts_by_score_and_assigns_ids() {
        let out = finalize_clips(
            vec![raw(50.0, 0.0, 30.0), raw(90.0, 100.0, 140.0)],
            limits(),
        )
        .unwrap();
        assert_eq!(out[0].id, "clip-01");
        assert_eq!(out[0].start_ms, 100_000);
        assert_eq!(out[0].title, "T");
        assert!((out[0].score - 0.9).abs() < 1e-6);
    }

    #[test]
    fn drops_overlaps_and_bad_durations_and_limits_count() {
        let out = finalize_clips(
            vec![
                raw(90.0, 100.0, 140.0),
                raw(80.0, 120.0, 160.0), // tumpang-tindih
                raw(70.0, 200.0, 205.0), // terlalu pendek
                raw(60.0, 300.0, 400.0), // terlalu panjang
                raw(55.0, 400.0, 440.0),
                raw(50.0, 500.0, 540.0), // melebihi clip_count
            ],
            limits(),
        )
        .unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].start_ms, 400_000);
    }

    #[test]
    fn drops_clips_starting_beyond_video_duration() {
        // Dari keluaran Gemini asli: klip dikarang di luar durasi video (701 dtk).
        let mut l = limits();
        l.source_duration_ms = 701_000;
        let out =
            finalize_clips(vec![raw(90.0, 100.0, 140.0), raw(95.0, 713.0, 800.0)], l).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].start_ms, 100_000);
    }

    #[test]
    fn clamps_end_to_source_duration() {
        let mut l = limits();
        l.source_duration_ms = 130_000;
        let out = finalize_clips(vec![raw(80.0, 100.0, 500.0)], l).unwrap();
        assert_eq!(out[0].end_ms, 130_000);
    }

    #[test]
    fn empty_result_is_error() {
        assert!(finalize_clips(vec![raw(80.0, 0.0, 1.0)], limits()).is_err());
        assert!(parse_clips("not json", limits()).is_err());
    }

    #[test]
    fn prompt_requests_extra_candidates() {
        use std::path::PathBuf;
        let req = CurateRequest {
            job_id: "j".into(),
            proxy_path: PathBuf::from("p.mp4"),
            transcript: Default::default(),
            source_duration_ms: 60_000,
            clip_count: 3,
            min_clip_secs: 10,
            max_clip_secs: 30,
            language: None,
            extra_instructions: None,
        };
        let p = build_user_prompt(&req);
        assert!(p.contains("select the 5 best"), "{p}");
        assert_eq!(requested_clip_count(3), 5);
        // Hasil akhir tetap dipotong ke clip_count oleh finalize_clips.
        assert_eq!(requested_clip_count(u32::MAX), u32::MAX);
    }

    #[test]
    fn parses_model_json() {
        let json = r#"{"clips":[{"title":"A","reason":"b","score":88,"start_seconds":10.5,"end_seconds":45}]}"#;
        let out = parse_clips(json, limits()).unwrap();
        assert_eq!(out[0].start_ms, 10_500);
    }
}
