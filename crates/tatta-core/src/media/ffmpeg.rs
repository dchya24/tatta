//! Runner subprocess FFmpeg: argumen bertipe (tanpa shell), parsing `-progress`,
//! dan pembatalan (proses dibunuh saat future di-drop).

use std::process::Stdio;

use tatta_types::{TattaError, TattaResult};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;

/// Argumen path/angka -> `String` tanpa shell, aman terhadap spasi dan karakter khusus.
pub fn arg(v: impl AsRef<std::ffi::OsStr>) -> String {
    v.as_ref().to_string_lossy().into_owned()
}

/// Detik dengan presisi milidetik untuk argumen `-ss` / `-t`.
pub fn secs(ms: u64) -> String {
    format!("{:.3}", ms as f64 / 1000.0)
}

/// Mengambil posisi waktu (ms) dari baris `-progress` (`out_time_us=...`).
pub fn parse_out_time_ms(line: &str) -> Option<u64> {
    let us: u64 = line.strip_prefix("out_time_us=")?.trim().parse().ok()?;
    Some(us / 1000)
}

/// Menjalankan `ffmpeg` dengan `args` (opsi global progres ditambahkan otomatis).
/// `total_ms` dipakai menghitung persen; tanpa itu `on_percent` tidak dipanggil.
pub async fn run_ffmpeg(
    args: &[String],
    total_ms: Option<u64>,
    on_percent: impl FnMut(f32),
) -> TattaResult<()> {
    run_ffmpeg_in(None, args, total_ms, on_percent).await
}

/// Seperti [`run_ffmpeg`] dengan direktori kerja opsional. Dipakai agar filter `ass=` bisa
/// merujuk file subtitle lewat nama relatif (menghindari escaping path di filtergraph).
pub async fn run_ffmpeg_in(
    cwd: Option<&std::path::Path>,
    args: &[String],
    total_ms: Option<u64>,
    mut on_percent: impl FnMut(f32),
) -> TattaResult<()> {
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-nostdin", "-loglevel", "error", "-nostats"])
        .args(["-progress", "pipe:1"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| TattaError::ExternalTool(format!("tidak bisa menjalankan ffmpeg: {e}")))?;

    let stdout = child.stdout.take().expect("stdout piped");
    let mut stderr = child.stderr.take().expect("stderr piped");
    let stderr_task = tokio::spawn(async move {
        let mut buf = String::new();
        let _ = stderr.read_to_string(&mut buf).await;
        buf
    });

    let mut lines = BufReader::new(stdout).lines();
    while let Some(line) = lines.next_line().await? {
        if let (Some(total), Some(ms)) = (total_ms, parse_out_time_ms(&line))
            && total > 0
        {
            on_percent((ms as f32 / total as f32 * 100.0).clamp(0.0, 100.0));
        }
    }

    let status = child.wait().await?;
    let stderr_text = stderr_task.await.unwrap_or_default();
    if status.success() {
        on_percent(100.0);
        Ok(())
    } else {
        let tail: String = stderr_text
            .lines()
            .rev()
            .take(5)
            .collect::<Vec<_>>()
            .join(" | ");
        Err(TattaError::ExternalTool(format!(
            "ffmpeg gagal ({status}): {tail}"
        )))
    }
}

/// Menjalankan `ffmpeg` pada level log `info` dan mengembalikan stderr (untuk filter analisis
/// seperti `silencedetect` yang melaporkan hasil lewat log).
pub async fn run_ffmpeg_stderr(args: &[String]) -> TattaResult<String> {
    let out = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-nostats", "-loglevel", "info"])
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| TattaError::ExternalTool(format!("tidak bisa menjalankan ffmpeg: {e}")))?;
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if out.status.success() {
        Ok(stderr)
    } else {
        let tail: String = stderr.lines().rev().take(5).collect::<Vec<_>>().join(" | ");
        Err(TattaError::ExternalTool(format!(
            "ffmpeg gagal ({}): {tail}",
            out.status
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_progress_lines() {
        assert_eq!(parse_out_time_ms("out_time_us=2500000"), Some(2500));
        assert_eq!(parse_out_time_ms("out_time_us=N/A"), None);
        assert_eq!(parse_out_time_ms("progress=continue"), None);
    }

    #[test]
    fn formats_seconds() {
        assert_eq!(secs(1500), "1.500");
        assert_eq!(secs(0), "0.000");
    }
}
