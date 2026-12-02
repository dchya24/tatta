//! Proxy resolusi/FPS rendah untuk analisis AI (PRD §6.1).

use std::path::Path;

use tatta_types::{ProxyProfile, SourceVideo, TattaResult};

use super::ffmpeg::{arg, run_ffmpeg};

pub fn proxy_args(src: &SourceVideo, out: &Path, p: &ProxyProfile) -> Vec<String> {
    let mut a: Vec<String> = vec![
        "-y".into(),
        "-i".into(),
        arg(&src.path),
        "-vf".into(),
        format!("fps={},scale=-2:{}", p.fps, p.height),
        "-c:v".into(),
        "libx264".into(),
        "-preset".into(),
        "veryfast".into(),
        "-crf".into(),
        "32".into(),
    ];
    if src.has_audio {
        a.extend(
            ["-c:a", "aac", "-ac", "1", "-b:a"]
                .into_iter()
                .map(String::from),
        );
        a.push(format!("{}k", p.audio_bitrate_kbps));
    } else {
        a.push("-an".into());
    }
    a.extend(["-movflags", "+faststart"].into_iter().map(String::from));
    a.push(arg(out));
    a
}

pub async fn build_proxy(
    src: &SourceVideo,
    out: &Path,
    profile: &ProxyProfile,
    on_percent: impl FnMut(f32),
) -> TattaResult<()> {
    run_ffmpeg(
        &proxy_args(src, out, profile),
        Some(src.duration_ms),
        on_percent,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn src(has_audio: bool) -> SourceVideo {
        SourceVideo {
            path: "/tmp/in put.mp4".into(),
            duration_ms: 10_000,
            width: 1920,
            height: 1080,
            fps: 30.0,
            has_audio,
        }
    }

    #[test]
    fn proxy_args_default_profile() {
        let a = proxy_args(&src(true), Path::new("out.mp4"), &ProxyProfile::default());
        assert!(a.contains(&"fps=1,scale=-2:360".to_string()));
        assert!(a.contains(&"64k".to_string()));
        assert!(a.contains(&"/tmp/in put.mp4".to_string())); // satu argumen utuh
        assert_eq!(a.last().unwrap(), "out.mp4");
    }

    #[test]
    fn proxy_args_without_audio_uses_an() {
        let a = proxy_args(&src(false), Path::new("o.mp4"), &ProxyProfile::default());
        assert!(a.contains(&"-an".to_string()));
        assert!(!a.contains(&"aac".to_string()));
    }
}
