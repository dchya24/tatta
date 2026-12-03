//! Render klip: potong + (opsional) reframe/subtitle lewat graph filter.

use std::path::Path;

use tatta_types::{ClipCandidate, TattaError, TattaResult};

use super::subtitle::is_safe_filter_filename;
use crate::media::encoder::VideoEncoder;
use crate::media::ffmpeg::{arg, run_ffmpeg_in, secs};
use crate::reframe::filter::VideoGraph;

/// Re-encode agar potongan akurat di titik non-keyframe. `graph` = filter video (reframe
/// dan/atau subtitle); `None` = tanpa filter.
pub fn cut_args(
    src: &Path,
    clip: &ClipCandidate,
    out: &Path,
    graph: Option<&VideoGraph>,
    encoder: VideoEncoder,
) -> Vec<String> {
    let mut a: Vec<String> = vec!["-y".into(), "-ss".into(), secs(clip.start_ms)];
    a.extend(["-i".into(), arg(src), "-t".into(), secs(clip.duration_ms())]);
    match graph {
        Some(VideoGraph::Simple(f)) => a.extend(["-vf".into(), f.clone()]),
        Some(VideoGraph::Complex(f)) => a.extend([
            "-filter_complex".into(),
            f.clone(),
            "-map".into(),
            "[v]".into(),
            "-map".into(),
            "0:a?".into(),
        ]),
        None => {}
    }
    a.extend(encoder.codec_args());
    a.extend(
        ["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]
            .into_iter()
            .map(String::from),
    );
    a.push(arg(out));
    a
}

/// Nama file subtitle yang aman dirujuk filter `ass=` (relatif terhadap direktori filenya).
pub fn subtitle_filter_name(ass_path: &Path) -> TattaResult<String> {
    ass_path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| is_safe_filter_filename(n))
        .map(str::to_owned)
        .ok_or_else(|| {
            TattaError::InvalidInput(format!(
                "nama file subtitle tidak aman: {}",
                ass_path.display()
            ))
        })
}

/// Memotong klip. Bila graph merujuk file subtitle, `cwd` harus direktori file ASS tersebut
/// (ffmpeg dijalankan di sana); path `src`/`out` diubah menjadi absolut lebih dulu.
pub async fn cut_clip(
    src: &Path,
    clip: &ClipCandidate,
    out: &Path,
    graph: Option<&VideoGraph>,
    encoder: VideoEncoder,
    cwd: Option<&Path>,
    on_percent: impl FnMut(f32),
) -> TattaResult<()> {
    let abs = |p: &Path| std::path::absolute(p).map_err(TattaError::from);
    let (src, out) = (abs(src)?, abs(out)?);
    run_ffmpeg_in(
        cwd,
        &cut_args(&src, clip, &out, graph, encoder),
        Some(clip.duration_ms()),
        on_percent,
    )
    .await
}

/// Nama file aman dari judul klip: `01_judul-klip.mp4`.
pub fn clip_filename(index: usize, title: &str) -> String {
    let mut slug = String::new();
    for c in title.chars() {
        if c.is_alphanumeric() {
            slug.extend(c.to_lowercase());
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-');
        }
    }
    let slug: String = slug.trim_end_matches('-').chars().take(50).collect();
    let slug = if slug.is_empty() { "klip".into() } else { slug };
    format!("{index:02}_{slug}.mp4")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip() -> ClipCandidate {
        ClipCandidate {
            id: "c".into(),
            title: "t".into(),
            reason: "r".into(),
            score: 0.5,
            start_ms: 61_500,
            end_ms: 91_500,
        }
    }

    #[test]
    fn cut_args_seek_before_input() {
        let a = cut_args(
            Path::new("in.mp4"),
            &clip(),
            Path::new("o.mp4"),
            None,
            VideoEncoder::Software,
        );
        let ss = a.iter().position(|x| x == "-ss").unwrap();
        let i = a.iter().position(|x| x == "-i").unwrap();
        assert!(ss < i);
        assert_eq!(a[ss + 1], "61.500");
        assert_eq!(a[a.iter().position(|x| x == "-t").unwrap() + 1], "30.000");
        assert!(!a.contains(&"-vf".to_string()));
    }

    #[test]
    fn simple_graph_uses_vf() {
        let g = VideoGraph::Simple("ass=a.ass".into());
        let a = cut_args(
            Path::new("in.mp4"),
            &clip(),
            Path::new("o.mp4"),
            Some(&g),
            VideoEncoder::Software,
        );
        assert!(a.windows(2).any(|w| w == ["-vf", "ass=a.ass"]));
    }

    #[test]
    fn complex_graph_maps_v_and_optional_audio() {
        let g = VideoGraph::Complex("[0:v]null[v]".into());
        let a = cut_args(
            Path::new("in.mp4"),
            &clip(),
            Path::new("o.mp4"),
            Some(&g),
            VideoEncoder::Software,
        );
        assert!(
            a.windows(2)
                .any(|w| w == ["-filter_complex", "[0:v]null[v]"])
        );
        assert!(a.windows(2).any(|w| w == ["-map", "[v]"]));
        assert!(a.windows(2).any(|w| w == ["-map", "0:a?"]));
    }

    #[test]
    fn subtitle_name_validation() {
        assert_eq!(
            subtitle_filter_name(Path::new("/x/y/clip-01.ass")).unwrap(),
            "clip-01.ass"
        );
        assert!(subtitle_filter_name(Path::new("/x/a b.ass")).is_err());
    }

    #[test]
    fn filenames_are_safe() {
        assert_eq!(
            clip_filename(1, "Kenapa AI/ML  Penting?!"),
            "01_kenapa-ai-ml-penting.mp4"
        );
        assert_eq!(clip_filename(2, "???"), "02_klip.mp4");
    }
}
