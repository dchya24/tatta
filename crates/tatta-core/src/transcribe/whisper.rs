//! Transkripsi lokal via `whisper-cli` (whisper.cpp) sebagai subprocess, dengan timestamp per kata.
//!
//! Memakai `-ml 1 -sow` agar setiap entri keluaran berupa satu kata, lalu kata-kata dikelompokkan
//! menjadi segmen. Format JSON diurai berdasarkan contoh keluaran `-oj`; verifikasi dengan
//! binary asli (lihat AGENTS.md).

use std::path::{Path, PathBuf};
use std::process::Stdio;

use async_trait::async_trait;
use serde_json::Value;
use tatta_ai::{AiError, TranscriptionProvider};
use tatta_types::{
    JobId, JobProgressEvent, JobStage, ProgressSink, Transcript, TranscriptSegment, WordTimestamp,
};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

pub struct WhisperCpp {
    pub bin: PathBuf,
    pub model: PathBuf,
    pub threads: Option<u32>,
}

impl WhisperCpp {
    pub fn new(bin: impl Into<PathBuf>, model: impl Into<PathBuf>) -> Self {
        Self {
            bin: bin.into(),
            model: model.into(),
            threads: None,
        }
    }
}

/// Argumen `whisper-cli`. Keluaran JSON ditulis ke `<out_prefix>.json`.
pub fn whisper_args(
    model: &Path,
    audio: &Path,
    out_prefix: &Path,
    language: Option<&str>,
    threads: Option<u32>,
) -> Vec<String> {
    let s = |p: &Path| p.to_string_lossy().into_owned();
    let mut a = vec![
        "-m".into(),
        s(model),
        "-f".into(),
        s(audio),
        "-l".into(),
        language.unwrap_or("auto").to_owned(),
        "-oj".into(),
        "-of".into(),
        s(out_prefix),
        "-ml".into(),
        "1".into(),
        "-sow".into(),
        "-pp".into(),
    ];
    if let Some(t) = threads {
        a.push("-t".into());
        a.push(t.to_string());
    }
    a
}

/// Mengambil persen dari baris stderr seperti `whisper_print_progress_callback: progress =  42%`.
pub fn parse_progress(line: &str) -> Option<f32> {
    let rest = line.split_once("progress =")?.1.trim();
    rest.strip_suffix('%')?.trim().parse().ok()
}

fn is_noise(text: &str) -> bool {
    let t = text.trim();
    t.is_empty() || (t.starts_with('[') && t.ends_with(']')) || t == "♪"
}

/// Mengurai JSON `-oj` menjadi (bahasa, daftar kata). Potongan sub-kata tanpa spasi di depan
/// digabung ke kata sebelumnya.
pub fn parse_whisper_json(json: &str) -> Result<(Option<String>, Vec<WordTimestamp>), String> {
    let v: Value =
        serde_json::from_str(json).map_err(|e| format!("JSON whisper tidak valid: {e}"))?;
    let language = v
        .pointer("/result/language")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let items = v
        .get("transcription")
        .and_then(Value::as_array)
        .ok_or("field 'transcription' tidak ada")?;

    let mut words: Vec<WordTimestamp> = Vec::new();
    for it in items {
        let text = it.get("text").and_then(Value::as_str).unwrap_or("");
        if is_noise(text) {
            continue;
        }
        let from = it.pointer("/offsets/from").and_then(Value::as_u64);
        let to = it.pointer("/offsets/to").and_then(Value::as_u64);
        let (Some(start_ms), Some(end_ms)) = (from, to) else {
            continue;
        };
        let starts_new = text.starts_with(char::is_whitespace);
        match words.last_mut() {
            Some(prev) if !starts_new => {
                prev.text.push_str(text.trim());
                prev.end_ms = prev.end_ms.max(end_ms);
            }
            _ => words.push(WordTimestamp {
                text: text.trim().to_owned(),
                start_ms,
                end_ms: end_ms.max(start_ms),
            }),
        }
    }
    spread_zero_durations(&mut words);
    Ok((language, words))
}

/// Durasi minimum (ms) untuk kata yang tidak punya jangkar waktu di akhir daftar.
const MIN_WORD_MS: u64 = 80;

/// whisper.cpp dengan `-ml 1` sering memberi beberapa kata berurutan timestamp yang sama
/// (durasi nol) lalu satu kata dengan durasi sebenarnya. Satu run kata berdurasi nol beserta kata
/// berdurasi positif sesudahnya dianggap membagi rentang itu; rentang dibagi sebanding jumlah
/// huruf. Hasilnya monoton dan tidak ada kata berdurasi nol, sehingga subtitle per kata tidak
/// melompat. Ini perkiraan, bukan waktu ucap sebenarnya.
fn spread_zero_durations(words: &mut [WordTimestamp]) {
    let mut i = 0;
    while i < words.len() {
        if words[i].end_ms > words[i].start_ms {
            i += 1;
            continue;
        }
        // words[i..j] berdurasi nol; j (bila ada) adalah jangkar berdurasi positif.
        let mut j = i;
        while j < words.len() && words[j].end_ms <= words[j].start_ms {
            j += 1;
        }
        let start = words[i].start_ms;
        let (last, end) = if j < words.len() {
            (j, words[j].end_ms)
        } else {
            let last = words.len() - 1;
            (last, start + MIN_WORD_MS * (last - i + 1) as u64)
        };
        let weights: Vec<u64> = words[i..=last]
            .iter()
            .map(|w| w.text.chars().count().max(1) as u64)
            .collect();
        let total: u64 = weights.iter().sum();
        let span = end.saturating_sub(start);
        let mut acc = 0u64;
        let mut cursor = start;
        for (w, weight) in words[i..=last].iter_mut().zip(&weights) {
            acc += weight;
            let to = start + span * acc / total;
            w.start_ms = cursor;
            w.end_ms = to.max(cursor);
            cursor = w.end_ms;
        }
        i = last + 1;
    }
}

/// Mengelompokkan kata menjadi segmen: pecah setelah tanda akhir kalimat, jeda panjang,
/// atau jumlah kata maksimum.
pub fn build_transcript(language: Option<String>, words: Vec<WordTimestamp>) -> Transcript {
    const MAX_GAP_MS: u64 = 1_000;
    const MAX_WORDS: usize = 30;

    let mut segments = Vec::new();
    let mut cur: Vec<WordTimestamp> = Vec::new();
    let flush = |cur: &mut Vec<WordTimestamp>, segments: &mut Vec<TranscriptSegment>| {
        if cur.is_empty() {
            return;
        }
        let words = std::mem::take(cur);
        segments.push(TranscriptSegment {
            start_ms: words[0].start_ms,
            end_ms: words[words.len() - 1].end_ms,
            text: words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            words,
        });
    };

    for w in words {
        if let Some(last) = cur.last()
            && w.start_ms.saturating_sub(last.end_ms) > MAX_GAP_MS
        {
            flush(&mut cur, &mut segments);
        }
        let ends_sentence = w.text.ends_with(['.', '?', '!', '…']);
        cur.push(w);
        if ends_sentence || cur.len() >= MAX_WORDS {
            flush(&mut cur, &mut segments);
        }
    }
    flush(&mut cur, &mut segments);
    Transcript { language, segments }
}

#[async_trait]
impl TranscriptionProvider for WhisperCpp {
    async fn transcribe(
        &self,
        job_id: &JobId,
        audio_path: PathBuf,
        language: Option<String>,
        progress: &dyn ProgressSink,
    ) -> Result<Transcript, AiError> {
        let out_prefix = audio_path.with_extension("");
        let args = whisper_args(
            &self.model,
            &audio_path,
            &out_prefix,
            language.as_deref(),
            self.threads,
        );

        let mut child = Command::new(&self.bin)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                AiError::Backend(format!(
                    "tidak bisa menjalankan '{}': {e} (pasang whisper.cpp atau set TATTA_WHISPER_BIN)",
                    self.bin.display()
                ))
            })?;

        let stderr = child.stderr.take().expect("stderr piped");
        let mut lines = BufReader::new(stderr).lines();
        let mut tail: Vec<String> = Vec::new();
        while let Some(line) = lines
            .next_line()
            .await
            .map_err(|e| AiError::Backend(e.to_string()))?
        {
            if let Some(p) = parse_progress(&line) {
                progress.emit(JobProgressEvent {
                    job_id: job_id.clone(),
                    stage: JobStage::Transcribe,
                    percent: p.clamp(0.0, 100.0),
                    message: "transkripsi (whisper.cpp)".into(),
                    clip_id: None,
                });
            } else {
                tail.push(line);
                if tail.len() > 5 {
                    tail.remove(0);
                }
            }
        }
        let status = child
            .wait()
            .await
            .map_err(|e| AiError::Backend(e.to_string()))?;
        if !status.success() {
            return Err(AiError::Backend(format!(
                "whisper-cli gagal ({status}): {}",
                tail.join(" | ")
            )));
        }

        let json_path = out_prefix.with_extension("json");
        let json = tokio::fs::read_to_string(&json_path).await.map_err(|e| {
            AiError::Backend(format!("tidak bisa membaca {}: {e}", json_path.display()))
        })?;
        let (detected, words) = parse_whisper_json(&json).map_err(AiError::Backend)?;
        Ok(build_transcript(detected.or(language), words))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "result": {"language": "id"},
      "transcription": [
        {"offsets": {"from": 0, "to": 320},   "text": "[_BEG_]"},
        {"offsets": {"from": 400, "to": 700}, "text": " Halo"},
        {"offsets": {"from": 700, "to": 1100}, "text": " semua."},
        {"offsets": {"from": 1200, "to": 1500}, "text": " Sela"},
        {"offsets": {"from": 1500, "to": 1800}, "text": "mat"},
        {"offsets": {"from": 1800, "to": 2000}, "text": " [MUSIC]"},
        {"offsets": {"from": 5000, "to": 5400}, "text": " Datang"}
      ]
    }"#;

    #[test]
    fn parses_words_and_merges_subwords() {
        let (lang, words) = parse_whisper_json(SAMPLE).unwrap();
        assert_eq!(lang.as_deref(), Some("id"));
        let texts: Vec<_> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["Halo", "semua.", "Selamat", "Datang"]);
        assert_eq!((words[2].start_ms, words[2].end_ms), (1200, 1800));
    }

    #[test]
    fn groups_segments_by_sentence_and_gap() {
        let (lang, words) = parse_whisper_json(SAMPLE).unwrap();
        let t = build_transcript(lang, words);
        let texts: Vec<_> = t.segments.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["Halo semua.", "Selamat", "Datang"]); // jeda 3.2s memecah
        assert_eq!(t.segments[0].start_ms, 400);
        assert_eq!(t.segments[0].words.len(), 2);
    }

    #[test]
    fn rejects_malformed_json() {
        assert!(parse_whisper_json("{}").is_err());
        assert!(parse_whisper_json("nope").is_err());
    }

    #[test]
    fn parses_progress_line() {
        assert_eq!(
            parse_progress("whisper_print_progress_callback: progress =  42%"),
            Some(42.0)
        );
        assert_eq!(parse_progress("something else"), None);
    }

    #[test]
    fn args_include_word_level_flags() {
        let a = whisper_args(
            Path::new("m.bin"),
            Path::new("a.wav"),
            Path::new("a"),
            Some("id"),
            Some(4),
        );
        assert!(a.windows(2).any(|w| w == ["-l", "id"]));
        assert!(a.windows(2).any(|w| w == ["-ml", "1"]));
        assert!(a.contains(&"-sow".to_string()));
        assert!(a.windows(2).any(|w| w == ["-t", "4"]));
        let auto = whisper_args(Path::new("m"), Path::new("a"), Path::new("a"), None, None);
        assert!(auto.windows(2).any(|w| w == ["-l", "auto"]));
    }

    /// Keluaran asli `whisper-cli` 1.x (`-oj -ml 1 -sow`, model large-v3-turbo-q5_0): ada segmen
    /// pembuka kosong (`[_BEG_]`) dan tiap kata berspasi di depan.
    #[test]
    fn parses_real_whisper_cli_output() {
        let json = r#"{"result":{"language":"id"},"transcription":[
            {"offsets":{"from":0,"to":20},"text":""},
            {"offsets":{"from":20,"to":4040},"text":" Terima"},
            {"offsets":{"from":4040,"to":7410},"text":" kasih"},
            {"offsets":{"from":7410,"to":10770},"text":" telah"},
            {"offsets":{"from":10770,"to":16200},"text":" menonton!"}]}"#;
        let (lang, words) = parse_whisper_json(json).expect("json valid");
        assert_eq!(lang.as_deref(), Some("id"));
        let texts: Vec<_> = words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(texts, ["Terima", "kasih", "telah", "menonton!"]);
        assert_eq!((words[0].start_ms, words[3].end_ms), (20, 16_200));
    }

    #[test]
    fn spreads_zero_duration_runs_over_anchor_span() {
        // Dari keluaran asli: "Tell me what" berdurasi nol, "you" menjadi jangkar.
        let json = r#"{"result":{"language":"en"},"transcription":[
            {"offsets":{"from":11200,"to":11200},"text":" Tell"},
            {"offsets":{"from":11200,"to":11200},"text":" me"},
            {"offsets":{"from":11200,"to":11200},"text":" what"},
            {"offsets":{"from":11200,"to":11580},"text":" you"},
            {"offsets":{"from":11580,"to":13200},"text":" know"}]}"#;
        let (_, w) = parse_whisper_json(json).expect("json valid");
        assert_eq!(w.len(), 5);
        assert!(w.iter().all(|x| x.end_ms > x.start_ms), "{w:?}");
        assert!(w.windows(2).all(|p| p[0].end_ms <= p[1].start_ms));
        assert_eq!((w[0].start_ms, w[3].end_ms), (11_200, 11_580));
        assert_eq!((w[4].start_ms, w[4].end_ms), (11_580, 13_200));
    }

    #[test]
    fn trailing_zero_duration_words_get_minimum_duration() {
        let json = r#"{"transcription":[
            {"offsets":{"from":1000,"to":1500},"text":" ok"},
            {"offsets":{"from":2000,"to":2000},"text":" a"},
            {"offsets":{"from":2000,"to":2000},"text":" b"}]}"#;
        let (_, w) = parse_whisper_json(json).expect("json valid");
        assert_eq!((w[0].start_ms, w[0].end_ms), (1000, 1500));
        assert!(w[1].end_ms > w[1].start_ms && w[2].end_ms > w[2].start_ms);
        assert_eq!(w[1].end_ms, w[2].start_ms);
    }
}
