//! Ekstraksi audio WAV 16 kHz mono untuk transkripsi dan deteksi jeda.

use std::path::Path;

use tatta_types::{SourceVideo, TattaError, TattaResult};

use super::ffmpeg::{arg, run_ffmpeg};

pub fn audio_args(src: &Path, out: &Path) -> Vec<String> {
    let mut a: Vec<String> = vec!["-y".into(), "-i".into(), arg(src), "-vn".into()];
    a.extend(
        ["-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"]
            .into_iter()
            .map(String::from),
    );
    a.push(arg(out));
    a
}

pub async fn extract_audio(
    src: &SourceVideo,
    out: &Path,
    on_percent: impl FnMut(f32),
) -> TattaResult<()> {
    if !src.has_audio {
        return Err(TattaError::InvalidInput(
            "video tidak memiliki audio".into(),
        ));
    }
    run_ffmpeg(
        &audio_args(&src.path, out),
        Some(src.duration_ms),
        on_percent,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_args_are_16k_mono_wav() {
        let a = audio_args(Path::new("in.mp4"), Path::new("a.wav"));
        assert!(a.windows(2).any(|w| w == ["-ar", "16000"]));
        assert!(a.windows(2).any(|w| w == ["-ac", "1"]));
        assert!(a.contains(&"-vn".to_string()));
        assert_eq!(a.last().unwrap(), "a.wav");
    }
}
