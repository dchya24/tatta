//! Analisis reframe satu klip: sampling frame → deteksi wajah → tracking → subjek aktif →
//! jalur crop. Inferensi dijalankan sinkron di dalam loop frame (ringan per frame).

use std::path::Path;

use tatta_types::{CropKeyframe, ReframeMode, SourceVideo, TattaResult};

use crate::media::silence::SilenceInterval;
use crate::reframe::planner::{PlanParams, Sample, plan_crop_path};
use crate::vision::detect::FaceDetector;
use crate::vision::frame::{Frame, analysis_size, for_each_frame, frame_diff, mouth_motion};
use crate::vision::speaker::{SpeakerParams, SpeakerSelector};
use crate::vision::track::Tracker;

#[derive(Debug, Clone)]
pub struct ReframeConfig {
    pub mode: ReframeMode,
    pub out_w: u32,
    pub out_h: u32,
    pub sample_fps: f32,
    pub analysis_width: u32,
    /// Skor minimum deteksi wajah yang dipakai.
    pub min_score: f32,
    /// Selisih luma rata-rata (0..1) yang dianggap pergantian scene.
    pub cut_threshold: f32,
    /// Mode `Auto`: crop hanya bila cakupan subjek ≥ nilai ini, selain itu blur-fit.
    pub min_coverage: f32,
    pub plan: PlanParams,
    pub speaker: SpeakerParams,
}

impl Default for ReframeConfig {
    fn default() -> Self {
        Self {
            mode: ReframeMode::Auto,
            out_w: 1080,
            out_h: 1920,
            sample_fps: 8.0,
            analysis_width: 640,
            min_score: 0.7,
            cut_threshold: 0.2,
            min_coverage: 0.3,
            plan: PlanParams::default(),
            speaker: SpeakerParams::default(),
        }
    }
}

/// Mode akhir yang dipakai untuk render klip.
#[derive(Debug, Clone, PartialEq)]
pub enum ReframePlan {
    Crop(Vec<CropKeyframe>),
    BlurFit,
}

#[derive(Debug, Clone)]
pub struct ReframeAnalysis {
    pub plan: ReframePlan,
    /// Fraksi sampel yang memiliki subjek (0..1).
    pub coverage: f32,
}

/// Memutuskan rencana akhir dari mode yang diminta dan hasil analisis.
pub fn decide(
    mode: ReframeMode,
    coverage: f32,
    min_coverage: f32,
    path: Vec<CropKeyframe>,
) -> ReframePlan {
    match mode {
        ReframeMode::BlurFit => ReframePlan::BlurFit,
        ReframeMode::Crop => ReframePlan::Crop(path),
        ReframeMode::Auto if coverage >= min_coverage => ReframePlan::Crop(path),
        ReframeMode::Auto => ReframePlan::BlurFit,
    }
}

/// Menganalisis `[clip_start_ms, clip_end_ms)` pada video sumber. `silences` dalam waktu absolut
/// (sumber) dan dipakai membekukan pemilihan pembicara. `on_percent` 0..100.
#[allow(clippy::too_many_arguments)]
pub async fn analyze_clip(
    src: &SourceVideo,
    clip_start_ms: u64,
    clip_end_ms: u64,
    silences: &[SilenceInterval],
    detector: &mut dyn FaceDetector,
    cfg: &ReframeConfig,
    mut on_percent: impl FnMut(f32),
) -> TattaResult<ReframeAnalysis> {
    let dur_ms = clip_end_ms.saturating_sub(clip_start_ms);
    let size = analysis_size(src.width, src.height, cfg.analysis_width);

    let mut tracker = Tracker::default();
    let mut selector = SpeakerSelector::new(cfg.speaker);
    let mut samples: Vec<Sample> = Vec::new();
    let mut prev: Option<Frame> = None;

    for_each_frame(
        Path::new(&src.path),
        clip_start_ms,
        dur_ms,
        cfg.sample_fps,
        size,
        |frame| {
            let t_ms = frame.t_ms;
            let cut = prev
                .as_ref()
                .is_some_and(|p| frame_diff(p, &frame) > cfg.cut_threshold);
            if cut {
                tracker.reset();
                selector.reset();
            }

            let faces: Vec<_> = detector
                .detect(&frame)?
                .into_iter()
                .filter(|f| f.score >= cfg.min_score)
                .collect();
            let tracks = tracker.update(t_ms, &faces);

            let motions: Vec<(u32, f32)> = tracks
                .iter()
                .map(|t| {
                    let m = match (&prev, cut) {
                        (Some(p), false) => mouth_motion(p, &frame, &t.bbox),
                        _ => 0.0,
                    };
                    (t.id, m)
                })
                .collect();
            let abs = clip_start_ms + t_ms;
            let in_silence = silences.iter().any(|s| s.start_ms <= abs && abs < s.end_ms);
            let active = selector.update(t_ms, &motions, in_silence);

            let target = active
                .and_then(|id| tracks.iter().find(|t| t.id == id))
                .map(|t| (t.bbox.cx(), t.bbox.cy()));
            samples.push(Sample { t_ms, target, cut });

            if dur_ms > 0 {
                on_percent((t_ms as f32 / dur_ms as f32 * 100.0).min(100.0));
            }
            prev = Some(frame);
            Ok(())
        },
    )
    .await?;

    let with_subject = samples.iter().filter(|s| s.target.is_some()).count();
    let coverage = if samples.is_empty() {
        0.0
    } else {
        with_subject as f32 / samples.len() as f32
    };
    let path = plan_crop_path(
        &samples, src.width, src.height, cfg.out_w, cfg.out_h, dur_ms, &cfg.plan,
    );
    on_percent(100.0);
    Ok(ReframeAnalysis {
        plan: decide(cfg.mode, coverage, cfg.min_coverage, path),
        coverage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decide_by_mode_and_coverage() {
        let p: Vec<CropKeyframe> = vec![];
        assert_eq!(
            decide(ReframeMode::BlurFit, 1.0, 0.3, p.clone()),
            ReframePlan::BlurFit
        );
        assert_eq!(
            decide(ReframeMode::Crop, 0.0, 0.3, p.clone()),
            ReframePlan::Crop(p.clone())
        );
        assert_eq!(
            decide(ReframeMode::Auto, 0.5, 0.3, p.clone()),
            ReframePlan::Crop(p.clone())
        );
        assert_eq!(decide(ReframeMode::Auto, 0.1, 0.3, p), ReframePlan::BlurFit);
    }
}
