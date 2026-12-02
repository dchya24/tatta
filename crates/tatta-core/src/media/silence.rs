//! Deteksi jeda ucapan (`silencedetect`) dan *snap* batas klip ke jeda/batas kata terdekat.

use std::path::Path;

use tatta_types::{ClipCandidate, TattaResult, WordTimestamp};

use super::ffmpeg::{arg, run_ffmpeg_stderr};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SilenceInterval {
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct SilenceParams {
    pub noise_db: f32,
    pub min_secs: f32,
}

impl Default for SilenceParams {
    fn default() -> Self {
        Self {
            noise_db: -30.0,
            min_secs: 0.3,
        }
    }
}

pub fn silence_args(audio: &Path, p: &SilenceParams) -> Vec<String> {
    vec![
        "-i".into(),
        arg(audio),
        "-af".into(),
        format!("silencedetect=noise={}dB:d={}", p.noise_db, p.min_secs),
        "-f".into(),
        "null".into(),
        "-".into(),
    ]
}

pub async fn detect_silence(audio: &Path, p: &SilenceParams) -> TattaResult<Vec<SilenceInterval>> {
    let stderr = run_ffmpeg_stderr(&silence_args(audio, p)).await?;
    Ok(parse_silencedetect(&stderr))
}

fn value_after(line: &str, key: &str) -> Option<f64> {
    let rest = line.split_once(key)?.1.trim_start();
    rest.split(|c: char| c.is_whitespace() || c == '|')
        .next()?
        .parse()
        .ok()
}

/// Mengurai log `silence_start: X` / `silence_end: Y | silence_duration: Z`.
/// Jeda yang belum ditutup di akhir audio diabaikan.
pub fn parse_silencedetect(stderr: &str) -> Vec<SilenceInterval> {
    let to_ms = |s: f64| (s.max(0.0) * 1000.0).round() as u64;
    let mut out = Vec::new();
    let mut open: Option<u64> = None;
    for line in stderr.lines() {
        if let Some(s) = value_after(line, "silence_start:") {
            open = Some(to_ms(s));
        } else if let Some(e) = value_after(line, "silence_end:")
            && let Some(start_ms) = open.take()
        {
            let end_ms = to_ms(e);
            if end_ms > start_ms {
                out.push(SilenceInterval { start_ms, end_ms });
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub struct SnapParams {
    /// Jarak maksimum batas boleh bergeser dari posisi awal.
    pub window_ms: u64,
    /// Sisa hening yang dipertahankan sebelum kata pertama.
    pub lead_pad_ms: u64,
    /// Sisa hening yang dipertahankan setelah kata terakhir.
    pub tail_pad_ms: u64,
}

impl Default for SnapParams {
    fn default() -> Self {
        Self {
            window_ms: 2_000,
            lead_pad_ms: 200,
            tail_pad_ms: 250,
        }
    }
}

/// Menggeser batas klip agar tidak memotong ucapan:
/// 1. awal → akhir jeda terdekat (awal ucapan), akhir → awal jeda terdekat (akhir ucapan);
/// 2. bila ada kata yang melintasi batas, batas digeser ke tepi kata (ke luar);
/// 3. hasil harus tetap dalam durasi sumber dan `min_ms..=max_ms`, jika tidak, batas aslinya dipakai.
pub fn snap_clip(
    clip: &ClipCandidate,
    silences: &[SilenceInterval],
    words: &[WordTimestamp],
    source_duration_ms: u64,
    min_ms: u64,
    max_ms: u64,
    p: &SnapParams,
) -> ClipCandidate {
    let near = |a: u64, b: u64| a.abs_diff(b) <= p.window_ms;

    let mut start = silences
        .iter()
        .filter(|s| near(s.end_ms, clip.start_ms))
        .min_by_key(|s| s.end_ms.abs_diff(clip.start_ms))
        .map(|s| s.end_ms.saturating_sub(p.lead_pad_ms).max(s.start_ms))
        .unwrap_or(clip.start_ms);
    let mut end = silences
        .iter()
        .filter(|s| near(s.start_ms, clip.end_ms))
        .min_by_key(|s| s.start_ms.abs_diff(clip.end_ms))
        .map(|s| (s.start_ms + p.tail_pad_ms).min(s.end_ms))
        .unwrap_or(clip.end_ms);

    for w in words {
        if w.start_ms < start && start < w.end_ms {
            start = w.start_ms;
        }
        if w.start_ms < end && end < w.end_ms {
            end = w.end_ms;
        }
    }
    let end = end.min(source_duration_ms);

    let mut out = clip.clone();
    if end > start && (min_ms..=max_ms).contains(&(end - start)) {
        out.start_ms = start;
        out.end_ms = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "\
[silencedetect @ 0x1] silence_start: 1.5
[silencedetect @ 0x1] silence_end: 2.25 | silence_duration: 0.75
[silencedetect @ 0x1] silence_start: 10
[silencedetect @ 0x1] silence_end: 10.4 | silence_duration: 0.4
[silencedetect @ 0x1] silence_start: 59.9
";

    #[test]
    fn parses_log_and_ignores_unclosed() {
        assert_eq!(
            parse_silencedetect(LOG),
            vec![
                SilenceInterval {
                    start_ms: 1_500,
                    end_ms: 2_250
                },
                SilenceInterval {
                    start_ms: 10_000,
                    end_ms: 10_400
                },
            ]
        );
    }

    fn clip(start_ms: u64, end_ms: u64) -> ClipCandidate {
        ClipCandidate {
            id: "c".into(),
            title: "t".into(),
            reason: "r".into(),
            score: 0.5,
            start_ms,
            end_ms,
        }
    }

    fn word(t: &str, s: u64, e: u64) -> WordTimestamp {
        WordTimestamp {
            text: t.into(),
            start_ms: s,
            end_ms: e,
        }
    }

    #[test]
    fn snaps_to_nearest_silences() {
        let sil = [
            SilenceInterval {
                start_ms: 9_000,
                end_ms: 9_800,
            },
            SilenceInterval {
                start_ms: 39_500,
                end_ms: 40_300,
            },
        ];
        let out = snap_clip(
            &clip(10_000, 40_000),
            &sil,
            &[],
            120_000,
            20_000,
            90_000,
            &SnapParams::default(),
        );
        assert_eq!(out.start_ms, 9_600); // 9_800 - 200 pad
        assert_eq!(out.end_ms, 39_750); // 39_500 + 250 pad
    }

    #[test]
    fn word_straddling_boundary_moves_outward() {
        let words = [word("halo", 9_900, 10_300), word("dunia", 39_800, 40_400)];
        let out = snap_clip(
            &clip(10_000, 40_000),
            &[],
            &words,
            120_000,
            20_000,
            90_000,
            &SnapParams::default(),
        );
        assert_eq!((out.start_ms, out.end_ms), (9_900, 40_400));
    }

    #[test]
    fn keeps_original_when_result_violates_limits() {
        // Snap akan membuat durasi < min -> pakai batas asli.
        let sil = [SilenceInterval {
            start_ms: 29_000,
            end_ms: 29_900,
        }];
        let out = snap_clip(
            &clip(10_000, 30_000),
            &sil,
            &[],
            120_000,
            20_000,
            90_000,
            &SnapParams::default(),
        );
        assert_eq!((out.start_ms, out.end_ms), (10_000, 30_000));
    }

    #[test]
    fn ignores_silences_outside_window() {
        let sil = [SilenceInterval {
            start_ms: 1_000,
            end_ms: 2_000,
        }];
        let out = snap_clip(
            &clip(10_000, 40_000),
            &sil,
            &[],
            120_000,
            20_000,
            90_000,
            &SnapParams::default(),
        );
        assert_eq!((out.start_ms, out.end_ms), (10_000, 40_000));
    }
}
