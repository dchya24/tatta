//! Inspeksi file video lokal via ffprobe.

use std::path::Path;

use serde_json::Value;
use tatta_types::{SourceVideo, TattaError, TattaResult};
use tokio::process::Command;

pub async fn probe(path: &Path) -> TattaResult<SourceVideo> {
    if !path.is_file() {
        return Err(TattaError::InvalidInput(format!(
            "file tidak ditemukan: {}",
            path.display()
        )));
    }
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .output()
        .await
        .map_err(|e| TattaError::ExternalTool(format!("tidak bisa menjalankan ffprobe: {e}")))?;
    if !out.status.success() {
        return Err(TattaError::InvalidInput(format!(
            "ffprobe menolak file: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    parse_probe(path, &String::from_utf8_lossy(&out.stdout))
}

/// "30000/1001" atau "25" -> fps.
fn parse_rate(s: &str) -> Option<f32> {
    match s.split_once('/') {
        Some((n, d)) => {
            let (n, d): (f32, f32) = (n.parse().ok()?, d.parse().ok()?);
            (d > 0.0).then_some(n / d)
        }
        None => s.parse().ok(),
    }
}

pub fn parse_probe(path: &Path, json: &str) -> TattaResult<SourceVideo> {
    let v: Value = serde_json::from_str(json)
        .map_err(|e| TattaError::ExternalTool(format!("keluaran ffprobe tidak valid: {e}")))?;
    let streams = v
        .get("streams")
        .and_then(Value::as_array)
        .ok_or_else(|| TattaError::InvalidInput("tidak ada stream pada file".into()))?;

    let is = |s: &Value, kind: &str| s.get("codec_type").and_then(Value::as_str) == Some(kind);
    let video = streams
        .iter()
        .find(|s| is(s, "video"))
        .ok_or_else(|| TattaError::InvalidInput("file tidak memiliki stream video".into()))?;
    let has_audio = streams.iter().any(|s| is(s, "audio"));

    let dim = |k: &str| video.get(k).and_then(Value::as_u64).map(|n| n as u32);
    let (width, height) = dim("width")
        .zip(dim("height"))
        .ok_or_else(|| TattaError::InvalidInput("resolusi video tidak terbaca".into()))?;

    let duration_secs = v
        .pointer("/format/duration")
        .or_else(|| video.get("duration"))
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|d| *d > 0.0)
        .ok_or_else(|| TattaError::InvalidInput("durasi video tidak terbaca".into()))?;

    let fps = video
        .get("avg_frame_rate")
        .and_then(Value::as_str)
        .and_then(parse_rate)
        .filter(|f| *f > 0.0)
        .or_else(|| {
            video
                .get("r_frame_rate")
                .and_then(Value::as_str)
                .and_then(parse_rate)
        })
        .unwrap_or(30.0);

    Ok(SourceVideo {
        path: path.to_path_buf(),
        duration_ms: (duration_secs * 1000.0).round() as u64,
        width,
        height,
        fps,
        has_audio,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
      "streams": [
        {"codec_type":"video","width":1920,"height":1080,"avg_frame_rate":"30000/1001","r_frame_rate":"30000/1001"},
        {"codec_type":"audio"}
      ],
      "format": {"duration":"3601.250000"}
    }"#;

    #[test]
    fn parses_sample() {
        let s = parse_probe(Path::new("a.mp4"), SAMPLE).unwrap();
        assert_eq!((s.width, s.height), (1920, 1080));
        assert_eq!(s.duration_ms, 3_601_250);
        assert!(s.has_audio);
        assert!((s.fps - 29.97).abs() < 0.01);
    }

    #[test]
    fn rejects_audio_only() {
        let j = r#"{"streams":[{"codec_type":"audio"}],"format":{"duration":"10"}}"#;
        assert!(parse_probe(Path::new("a.mp3"), j).is_err());
    }

    #[test]
    fn rate_parsing() {
        assert_eq!(parse_rate("25"), Some(25.0));
        assert_eq!(parse_rate("0/0"), None);
    }
}
