//! Pemilihan encoder H.264 untuk render (PRD F-10): hardware bila ada, fallback software.
//!
//! Argumen dibangun murni (`codec_args`) dan keluaran `ffmpeg -encoders` diurai murni
//! (`parse_available`). Deteksi nyata memakai test-encode satu klip kecil, karena encoder yang
//! terdaftar belum tentu bisa dipakai (mis. tanpa GPU).

use std::collections::HashSet;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VideoEncoder {
    #[default]
    Software,
    Nvenc,
    Qsv,
    Amf,
    VideoToolbox,
}

impl VideoEncoder {
    /// Kandidat hardware, urut prioritas deteksi.
    pub const HARDWARE: [VideoEncoder; 4] = [Self::VideoToolbox, Self::Nvenc, Self::Qsv, Self::Amf];

    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Self::Software => "libx264",
            Self::Nvenc => "h264_nvenc",
            Self::Qsv => "h264_qsv",
            Self::Amf => "h264_amf",
            Self::VideoToolbox => "h264_videotoolbox",
        }
    }

    /// Argumen codec video (tanpa audio). Kualitas setara kira-kira CRF 20 libx264.
    pub fn codec_args(self) -> Vec<String> {
        let a: &[&str] = match self {
            Self::Software => &[
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p",
            ],
            Self::Nvenc => &[
                "-c:v",
                "h264_nvenc",
                "-preset",
                "p5",
                "-rc",
                "vbr",
                "-cq",
                "21",
                "-b:v",
                "0",
                "-pix_fmt",
                "yuv420p",
            ],
            Self::Qsv => &[
                "-c:v",
                "h264_qsv",
                "-global_quality",
                "21",
                "-pix_fmt",
                "yuv420p",
            ],
            Self::Amf => &[
                "-c:v", "h264_amf", "-quality", "balanced", "-rc", "cqp", "-qp_i", "21", "-qp_p",
                "21", "-pix_fmt", "yuv420p",
            ],
            Self::VideoToolbox => &[
                "-c:v",
                "h264_videotoolbox",
                "-q:v",
                "65",
                "-pix_fmt",
                "yuv420p",
            ],
        };
        a.iter().map(|s| (*s).to_owned()).collect()
    }
}

/// Mengurai keluaran `ffmpeg -encoders` menjadi encoder hardware yang terdaftar.
pub fn parse_available(encoders_output: &str) -> Vec<VideoEncoder> {
    let names: HashSet<&str> = encoders_output
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let flags = it.next()?;
            let name = it.next()?;
            flags.starts_with('V').then_some(name)
        })
        .collect();
    VideoEncoder::HARDWARE
        .into_iter()
        .filter(|e| names.contains(e.ffmpeg_name()))
        .collect()
}

/// Test-encode singkat untuk memastikan encoder benar-benar berjalan di mesin ini.
async fn probe(enc: VideoEncoder) -> bool {
    let mut cmd = Command::new("ffmpeg");
    cmd.args([
        "-v",
        "error",
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=1080x1920:r=30:d=0.5",
    ])
    .args(enc.codec_args())
    .args(["-frames:v", "5", "-f", "null", "-"])
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(15), cmd.status()).await {
        Ok(Ok(status)) => status.success(),
        _ => false,
    }
}

/// Encoder hardware pertama yang terdaftar dan lolos test-encode, atau `Software`.
pub async fn detect_best() -> VideoEncoder {
    let listed = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    for enc in parse_available(&listed) {
        if probe(enc).await {
            return enc;
        }
    }
    VideoEncoder::Software
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "Encoders:
 V..... = Video
 ------
 V....D libx264              libx264 H.264 / AVC / MPEG-4 AVC / MPEG-4 part 10 (codec h264)
 V....D h264_nvenc           NVIDIA NVENC H.264 encoder (codec h264)
 V....D h264_qsv             H.264 / AVC / MPEG-4 AVC (Intel Quick Sync Video acceleration)
 A....D aac                  AAC (Advanced Audio Coding)
 V....D hevc_nvenc           NVIDIA NVENC hevc encoder (codec hevc)
";

    #[test]
    fn parses_only_listed_h264_hardware_encoders() {
        assert_eq!(
            parse_available(SAMPLE),
            vec![VideoEncoder::Nvenc, VideoEncoder::Qsv]
        );
        assert!(parse_available("").is_empty());
    }

    #[test]
    fn codec_args_name_the_right_encoder() {
        for e in [VideoEncoder::Software]
            .into_iter()
            .chain(VideoEncoder::HARDWARE)
        {
            let a = e.codec_args();
            assert!(
                a.windows(2).any(|w| w == ["-c:v", e.ffmpeg_name()]),
                "{e:?}"
            );
            assert!(a.windows(2).any(|w| w == ["-pix_fmt", "yuv420p"]));
        }
    }

    #[tokio::test]
    async fn detect_best_never_fails() {
        // Tanpa ffmpeg/GPU hasilnya Software; dengan GPU salah satu encoder HW.
        let _ = detect_best().await;
    }
}
