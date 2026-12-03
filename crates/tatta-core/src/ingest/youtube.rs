//! Impor video dari URL YouTube lewat `yt-dlp` sebagai subprocess (PRD F-02, §6.6).
//!
//! Argumen dibangun sebagai `Vec<String>` tanpa shell. URL divalidasi ketat sebelum menjadi
//! argumen, dan selalu didahului `--` agar tidak terbaca sebagai opsi.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tatta_types::{JobId, JobProgressEvent, JobStage, ProgressSink, TattaError, TattaResult};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;

pub const DEFAULT_YTDLP_BIN: &str = "yt-dlp";
/// Tinggi maksimum unduhan (px); lebih dari ini tidak perlu karena keluaran 1080x1920.
pub const DEFAULT_MAX_HEIGHT: u32 = 1080;
/// Nama dasar file hasil unduhan di folder tujuan (`source.mp4`).
pub const SOURCE_STEM: &str = "source";

const ALLOWED_HOSTS: [&str; 5] = [
    "youtube.com",
    "www.youtube.com",
    "m.youtube.com",
    "music.youtube.com",
    "youtu.be",
];

/// `true` bila input tampak seperti URL (bukan path file).
pub fn is_url(input: &str) -> bool {
    let t = input.trim_start().to_ascii_lowercase();
    t.starts_with("http://") || t.starts_with("https://")
}

fn invalid(msg: impl Into<String>) -> TattaError {
    TattaError::InvalidInput(msg.into())
}

/// Memvalidasi URL video YouTube dan mengembalikan bentuk yang aman dipakai sebagai argumen.
/// Hanya `https`, host YouTube yang dikenal (tanpa userinfo/port), dan jalur video
/// (`/watch`, `/shorts/`, `/live/`, `/embed/`, atau `youtu.be/<id>`).
pub fn validate_youtube_url(raw: &str) -> TattaResult<String> {
    let url = raw.trim();
    if url.is_empty() || url.len() > 2048 {
        return Err(invalid("URL kosong atau terlalu panjang"));
    }
    if !url.is_ascii() || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid("URL mengandung karakter yang tidak diizinkan"));
    }
    let rest = url
        .strip_prefix("https://")
        .ok_or_else(|| invalid("URL harus diawali https://"))?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains(['@', ':']) {
        return Err(invalid("URL tidak boleh memuat userinfo atau port"));
    }
    let host = authority.to_ascii_lowercase();
    if !ALLOWED_HOSTS.contains(&host.as_str()) {
        return Err(invalid(format!("host bukan YouTube: {authority}")));
    }
    let path = tail.split(['?', '#']).next().unwrap_or("");
    let ok = if host == "youtu.be" {
        path.len() > 1
    } else {
        ["/watch", "/shorts/", "/live/", "/embed/"]
            .iter()
            .any(|p| path.starts_with(p))
    };
    if !ok {
        return Err(invalid(
            "bukan URL video YouTube (playlist/kanal tidak didukung)",
        ));
    }
    Ok(url.to_owned())
}

/// Metadata video dari `yt-dlp --dump-single-json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoMeta {
    pub id: String,
    pub title: String,
    pub uploader: Option<String>,
    pub duration_secs: Option<f64>,
    pub is_live: bool,
}

pub fn parse_metadata(json: &str) -> Result<VideoMeta, String> {
    let v: Value =
        serde_json::from_str(json).map_err(|e| format!("JSON yt-dlp tidak valid: {e}"))?;
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    let live_status = s("live_status").unwrap_or_default();
    Ok(VideoMeta {
        id: s("id").ok_or("field 'id' tidak ada")?,
        title: s("title").ok_or("field 'title' tidak ada")?,
        uploader: s("uploader"),
        duration_secs: v.get("duration").and_then(Value::as_f64),
        is_live: v.get("is_live").and_then(Value::as_bool).unwrap_or(false)
            || live_status == "is_live"
            || live_status == "is_upcoming",
    })
}

pub fn metadata_args(url: &str) -> Vec<String> {
    [
        "--no-playlist",
        "--no-warnings",
        "--skip-download",
        "--dump-single-json",
        "--",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .chain([url.to_owned()])
    .collect()
}

/// Argumen unduhan: format terbaik sampai `max_height`, digabung ke `<out_dir>/source.mp4`.
pub fn download_args(url: &str, out_dir: &Path, max_height: u32) -> Vec<String> {
    // '%' pada path harus di-escape agar tidak dibaca sebagai field template yt-dlp.
    let dir = out_dir.to_string_lossy().replace('%', "%%");
    let template = Path::new(&dir).join(format!("{SOURCE_STEM}.%(ext)s"));
    vec![
        "--no-playlist".into(),
        "--no-warnings".into(),
        "--newline".into(),
        "-f".into(),
        format!("bv*[height<={max_height}]+ba/b[height<={max_height}]"),
        "--merge-output-format".into(),
        "mp4".into(),
        "-o".into(),
        template.to_string_lossy().into_owned(),
        "--".into(),
        url.to_owned(),
    ]
}

/// Persen dari baris seperti `[download]  45.2% of 7.40MiB at ...` atau `[download] 100% of ...`.
pub fn parse_download_progress(line: &str) -> Option<f32> {
    let rest = line.trim().strip_prefix("[download]")?.trim_start();
    let pct = rest.split_whitespace().next()?.strip_suffix('%')?;
    pct.parse::<f32>()
        .ok()
        .filter(|p| (0.0..=100.0).contains(p))
}

fn is_destination_line(line: &str) -> bool {
    line.trim().starts_with("[download] Destination:")
}

/// Perkiraan progres keseluruhan: aliran video (≈85%) lalu audio (≈15%); penggabungan sisanya.
fn overall_percent(streams_seen: u32, p: f32) -> f32 {
    if streams_seen <= 1 {
        p * 0.85
    } else {
        85.0 + p * 0.14
    }
}

pub struct YtDlp {
    bin: PathBuf,
}

impl YtDlp {
    pub fn new(bin: impl Into<PathBuf>) -> Self {
        Self { bin: bin.into() }
    }

    fn command(&self, args: &[String]) -> Command {
        let mut c = Command::new(&self.bin);
        c.args(args).stdin(Stdio::null()).kill_on_drop(true);
        c
    }

    fn spawn_err(&self, e: std::io::Error) -> TattaError {
        TattaError::ExternalTool(format!(
            "tidak bisa menjalankan '{}': {e} (pasang yt-dlp atau set TATTA_YTDLP_BIN)",
            self.bin.display()
        ))
    }

    /// Mengambil metadata tanpa mengunduh. Livestream ditolak.
    pub async fn metadata(&self, url: &str) -> TattaResult<VideoMeta> {
        let url = validate_youtube_url(url)?;
        let out = self
            .command(&metadata_args(&url))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .await
            .map_err(|e| self.spawn_err(e))?;
        if !out.status.success() {
            return Err(TattaError::ExternalTool(format!(
                "yt-dlp gagal: {}",
                last_error_line(&String::from_utf8_lossy(&out.stderr))
            )));
        }
        let meta = parse_metadata(&String::from_utf8_lossy(&out.stdout))
            .map_err(TattaError::ExternalTool)?;
        if meta.is_live {
            return Err(invalid("livestream yang sedang berlangsung tidak didukung"));
        }
        Ok(meta)
    }

    /// Mengunduh video ke `<out_dir>/source.mp4` dan melaporkan progres pada stage Ingest.
    /// Membatalkan future ini mematikan proses yt-dlp.
    pub async fn download(
        &self,
        job_id: &JobId,
        url: &str,
        out_dir: &Path,
        max_height: u32,
        sink: &dyn ProgressSink,
    ) -> TattaResult<PathBuf> {
        let url = validate_youtube_url(url)?;
        tokio::fs::create_dir_all(out_dir).await?;
        let out_dir = std::path::absolute(out_dir)?;
        let emit = |percent: f32, message: &str| {
            sink.emit(JobProgressEvent {
                job_id: job_id.clone(),
                stage: JobStage::Ingest,
                percent,
                message: message.to_owned(),
                clip_id: None,
            });
        };
        emit(0.0, "mengunduh video");

        let mut child = self
            .command(&download_args(&url, &out_dir, max_height))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| self.spawn_err(e))?;
        let stdout = child.stdout.take().map(BufReader::new);
        let mut stderr = child.stderr.take();

        let read_err = async {
            let mut buf = String::new();
            if let Some(s) = stderr.as_mut() {
                let _ = s.read_to_string(&mut buf).await;
            }
            buf
        };
        let read_out = async {
            let Some(out) = stdout else { return };
            let mut lines = out.lines();
            let mut streams = 0u32;
            while let Ok(Some(line)) = lines.next_line().await {
                if is_destination_line(&line) {
                    streams += 1;
                } else if let Some(p) = parse_download_progress(&line) {
                    emit(overall_percent(streams, p), "mengunduh video");
                }
            }
        };
        let (err_text, ()) = tokio::join!(read_err, read_out);
        let status = child.wait().await?;
        if !status.success() {
            return Err(TattaError::ExternalTool(format!(
                "yt-dlp gagal: {}",
                last_error_line(&err_text)
            )));
        }
        let path = out_dir.join(format!("{SOURCE_STEM}.mp4"));
        if !path.is_file() {
            return Err(TattaError::ExternalTool(
                "yt-dlp selesai tetapi source.mp4 tidak ditemukan".into(),
            ));
        }
        emit(100.0, "unduhan selesai");
        Ok(path)
    }
}

/// Hasil `fetch_source`: file sumber lokal dan metadata videonya.
#[derive(Debug, Clone)]
pub struct FetchedSource {
    pub path: PathBuf,
    pub meta: VideoMeta,
}

/// Memastikan video dari `url` ada di `<dir>/source.mp4`: mengambil metadata (validasi URL,
/// tolak livestream), lalu mengunduh kecuali `reuse` dan file sudah ada.
pub async fn fetch_source(
    ytdlp: &YtDlp,
    job_id: &JobId,
    url: &str,
    dir: &Path,
    reuse: bool,
    sink: &dyn ProgressSink,
) -> TattaResult<FetchedSource> {
    let meta = ytdlp.metadata(url).await?;
    let cached = dir.join(format!("{SOURCE_STEM}.mp4"));
    let path = if reuse && cached.is_file() {
        cached
    } else {
        ytdlp
            .download(job_id, url, dir, DEFAULT_MAX_HEIGHT, sink)
            .await?
    };
    Ok(FetchedSource { path, meta })
}

fn last_error_line(stderr: &str) -> String {
    stderr
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("tanpa keterangan")
        .chars()
        .take(300)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_youtube_video_urls() {
        for u in [
            "https://www.youtube.com/watch?v=uJqaGLmZpGo",
            "https://youtube.com/watch?v=abc&t=10s",
            "https://m.youtube.com/watch?v=abc",
            "https://youtu.be/uJqaGLmZpGo?si=x",
            "https://www.youtube.com/shorts/abc123",
            "https://www.youtube.com/live/abc123",
            "  https://WWW.YouTube.com/watch?v=abc  ",
        ] {
            assert!(validate_youtube_url(u).is_ok(), "{u}");
        }
    }

    #[test]
    fn rejects_unsafe_or_foreign_urls() {
        for u in [
            "",
            "-f best",
            "--exec=rm",
            "http://www.youtube.com/watch?v=abc",
            "https://youtube.com.evil.com/watch?v=abc",
            "https://evil.com/watch?v=abc&u=youtube.com",
            "https://user@www.youtube.com/watch?v=abc",
            "https://www.youtube.com:8080/watch?v=abc",
            "https://www.youtube.com/playlist?list=PL1",
            "https://www.youtube.com/@channel",
            "https://youtu.be/",
            "https://www.youtube.com/watch?v=a b",
            "https://www.youtube.com/watch?v=abc\n--exec=x",
            "https://www.youtube.com/watch?v=é",
            "file:///etc/passwd",
        ] {
            assert!(validate_youtube_url(u).is_err(), "{u:?}");
        }
    }

    #[test]
    fn detects_urls_vs_paths() {
        assert!(is_url("https://youtu.be/x"));
        assert!(is_url("HTTP://x"));
        assert!(!is_url("video.mp4"));
        assert!(!is_url("/home/u/https://x.mp4"));
    }

    #[test]
    fn url_comes_after_double_dash() {
        let a = download_args("https://youtu.be/x", Path::new("/tmp/w"), 720);
        let dd = a.iter().position(|x| x == "--").unwrap();
        assert_eq!(dd, a.len() - 2);
        assert_eq!(a[a.len() - 1], "https://youtu.be/x");
        assert!(a.contains(&"bv*[height<=720]+ba/b[height<=720]".to_string()));
        let m = metadata_args("https://youtu.be/x");
        assert_eq!(m[m.len() - 2], "--");
    }

    #[test]
    fn escapes_percent_in_output_dir() {
        let a = download_args("https://youtu.be/x", Path::new("/tmp/100%/w"), 720);
        let o = a.iter().position(|x| x == "-o").unwrap();
        // Pemisah path mengikuti platform (`\` di Windows), jadi bandingkan lewat `join`.
        let expected = Path::new("/tmp/100%%/w").join("source.%(ext)s");
        assert_eq!(a[o + 1], expected.to_string_lossy());
        assert!(a[o + 1].contains("100%%"), "% harus di-escape");
    }

    #[test]
    fn parses_download_progress_lines() {
        assert_eq!(
            parse_download_progress("[download]   0.0% of    7.40MiB at  Unknown B/s ETA Unknown"),
            Some(0.0)
        );
        assert_eq!(
            parse_download_progress("[download]  45.2% of ~  7.40MiB at  1.2MiB/s ETA 00:03"),
            Some(45.2)
        );
        assert_eq!(
            parse_download_progress("[download] 100% of    7.40MiB in 00:00:01 at 5.2MiB/s"),
            Some(100.0)
        );
        assert_eq!(
            parse_download_progress("[download] Destination: x.mp4"),
            None
        );
        assert_eq!(parse_download_progress("[Merger] Merging formats"), None);
        assert!(is_destination_line(
            "[download] Destination: out/source.f401.mp4"
        ));
    }

    #[test]
    fn overall_percent_reserves_room_for_audio_and_merge() {
        assert_eq!(overall_percent(1, 100.0), 85.0);
        assert!(overall_percent(2, 100.0) < 100.0);
        assert!(overall_percent(2, 0.0) >= 85.0);
    }

    #[test]
    fn parses_metadata_and_flags_live() {
        let j =
            r#"{"id":"abc","title":"Judul","uploader":"Kanal","duration":701.0,"is_live":false}"#;
        let m = parse_metadata(j).unwrap();
        assert_eq!((m.id.as_str(), m.title.as_str()), ("abc", "Judul"));
        assert_eq!(m.duration_secs, Some(701.0));
        assert!(!m.is_live);
        let live = r#"{"id":"a","title":"t","live_status":"is_live"}"#;
        assert!(parse_metadata(live).unwrap().is_live);
        assert!(parse_metadata("{}").is_err());
        assert!(parse_metadata("bukan json").is_err());
    }

    #[tokio::test]
    async fn missing_binary_reports_external_tool_error() {
        let y = YtDlp::new("tatta-nonexistent-yt-dlp");
        let e = y.metadata("https://youtu.be/abc").await.unwrap_err();
        assert!(matches!(e, TattaError::ExternalTool(_)), "{e:?}");
    }

    #[tokio::test]
    async fn invalid_url_never_reaches_the_process() {
        let y = YtDlp::new("tatta-nonexistent-yt-dlp");
        let e = y.metadata("--exec=x").await.unwrap_err();
        assert!(matches!(e, TattaError::InvalidInput(_)), "{e:?}");
    }
}
