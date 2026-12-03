//! Orkestrator pipeline: state machine bertipe (PRD §3.1, §5).
//!
//! M3: Ingest → Prepare → Transcribe → Curate → Refine → Reframe → Render (9:16 + subtitle).
//! Checkpoint SQLite dan resume menyusul di M4.

use std::path::{Path, PathBuf};

use tatta_ai::{ClipCuratorProvider, CurateRequest, TranscriptionProvider};
use tatta_types::{
    ClipCandidate, JobId, JobProgressEvent, JobStage, ProgressSink, ProxyProfile, SourceVideo,
    SubtitleStyle, TattaError, TattaResult, Transcript, WordTimestamp,
};

use crate::media::silence::{self, SilenceInterval, SilenceParams, SnapParams};
use crate::media::{audio, compress};
use crate::reframe::analyze::{ReframeConfig, ReframePlan, analyze_clip};
use crate::reframe::filter::{VideoGraph, blurfit_graph, crop_graph, plain_graph};
use crate::render::subtitle::{AssOptions, build_ass};
use crate::vision::detect::FaceDetector;
use crate::{ingest, render::cut};

/// Konteks yang dibawa antar stage.
pub struct JobContext<'a> {
    pub job_id: JobId,
    pub sink: &'a dyn ProgressSink,
}

impl JobContext<'_> {
    pub fn progress(&self, stage: JobStage, percent: f32, message: impl Into<String>) {
        self.emit(stage, percent, message, None);
    }

    fn emit(&self, stage: JobStage, percent: f32, message: impl Into<String>, clip: Option<&str>) {
        self.sink.emit(JobProgressEvent {
            job_id: self.job_id.clone(),
            stage,
            percent,
            message: message.into(),
            clip_id: clip.map(str::to_owned),
        });
    }
}

#[derive(Debug, Clone)]
pub struct ClipJobOptions {
    pub input: PathBuf,
    pub out_dir: PathBuf,
    pub clip_count: u32,
    pub min_clip_secs: u32,
    pub max_clip_secs: u32,
    pub language: Option<String>,
    pub extra_instructions: Option<String>,
    pub proxy: ProxyProfile,
    /// Geser batas klip ke jeda ucapan / batas kata (stage Refine).
    pub snap: bool,
    /// Bakar subtitle (butuh transkrip dan libass).
    pub subtitles: bool,
    pub subtitle_style: SubtitleStyle,
    /// Reframe 9:16; `None` = pertahankan rasio sumber (perilaku M2).
    pub reframe: Option<ReframeConfig>,
    /// `false` = berhenti setelah kurasi dan refine (hanya menulis `candidates.json`).
    pub render: bool,
    /// Pakai ulang `proxy.mp4`, `audio.wav`, dan `transcript.json` di `work/` bila masih segar
    /// (tidak lebih tua dari sumber/audio, dan bahasa transkrip cocok). Berguna untuk mengulang
    /// kurasi tanpa transkripsi ulang. Perubahan profil proxy tidak terdeteksi.
    pub reuse_work: bool,
}

#[derive(Debug)]
pub struct ClipJobResult {
    pub source: SourceVideo,
    pub transcript: Transcript,
    pub candidates: Vec<ClipCandidate>,
    pub outputs: Vec<PathBuf>,
}

fn io_err(what: &str, e: impl std::fmt::Display) -> TattaError {
    TattaError::Io(format!("{what}: {e}"))
}

/// Artefak di `work/` boleh dipakai ulang bila tidak kosong dan tidak lebih tua dari
/// `newer_than`.
async fn reusable(path: &Path, newer_than: &Path) -> bool {
    let (Ok(a), Ok(b)) = (
        tokio::fs::metadata(path).await,
        tokio::fs::metadata(newer_than).await,
    ) else {
        return false;
    };
    a.len() > 0 && matches!((a.modified(), b.modified()), (Ok(am), Ok(bm)) if am >= bm)
}

/// Transkrip cache dipakai bila segar dan bahasanya cocok dengan yang diminta (jika ada).
async fn load_cached_transcript(
    path: &Path,
    audio: &Path,
    language: Option<&str>,
) -> Option<Transcript> {
    if !reusable(path, audio).await {
        return None;
    }
    let tr: Transcript = serde_json::from_slice(&tokio::fs::read(path).await.ok()?).ok()?;
    match (language, tr.language.as_deref()) {
        (Some(want), got) if got != Some(want) => None,
        _ => Some(tr),
    }
}

async fn write_json<T: serde::Serialize>(path: PathBuf, value: &T) -> TattaResult<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| io_err("serialisasi", e))?;
    tokio::fs::write(path, bytes).await?;
    Ok(())
}

fn all_words(t: &Transcript) -> Vec<WordTimestamp> {
    t.segments.iter().flat_map(|s| s.words.clone()).collect()
}

/// Menjalankan pipeline. Membatalkan future ini juga mematikan subprocess FFmpeg/whisper.
/// `transcriber = None` melewati transkripsi (tanpa subtitle; snap hanya berbasis jeda).
/// `detector = None` membuat reframe memakai blur-fit (tanpa crop mengikuti wajah).
pub async fn run_clip_job(
    ctx: &JobContext<'_>,
    opts: &ClipJobOptions,
    curator: &dyn ClipCuratorProvider,
    transcriber: Option<&dyn TranscriptionProvider>,
    mut detector: Option<&mut dyn FaceDetector>,
) -> TattaResult<ClipJobResult> {
    // Path absolut: ffmpeg untuk subtitle dijalankan di direktori kerja lain.
    let input = std::path::absolute(&opts.input)?;
    let out_dir = std::path::absolute(&opts.out_dir)?;
    let work_dir = out_dir.join("work");
    tokio::fs::create_dir_all(&work_dir).await?;

    // Ingest
    ctx.progress(JobStage::Ingest, 0.0, "memeriksa video");
    let source = ingest::local::probe(&input).await?;
    ctx.progress(
        JobStage::Ingest,
        100.0,
        format!(
            "{}x{} {:.0}s{}",
            source.width,
            source.height,
            source.duration_ms as f64 / 1000.0,
            if source.has_audio {
                ""
            } else {
                " (tanpa audio)"
            }
        ),
    );

    // Prepare: proxy untuk AI + audio WAV untuk Whisper dan deteksi jeda
    let proxy_path = work_dir.join("proxy.mp4");
    ctx.progress(JobStage::Prepare, 0.0, "membuat proxy analisis");
    if opts.reuse_work && reusable(&proxy_path, &input).await {
        ctx.progress(JobStage::Prepare, 80.0, "memakai ulang proxy");
    } else {
        compress::build_proxy(&source, &proxy_path, &opts.proxy, |p| {
            ctx.progress(JobStage::Prepare, p * 0.8, "membuat proxy analisis");
        })
        .await?;
    }

    let audio_path = work_dir.join("audio.wav");
    let has_audio_file = if source.has_audio {
        if opts.reuse_work && reusable(&audio_path, &input).await {
            ctx.progress(JobStage::Prepare, 100.0, "memakai ulang audio");
        } else {
            audio::extract_audio(&source, &audio_path, |p| {
                ctx.progress(JobStage::Prepare, 80.0 + p * 0.2, "mengekstrak audio");
            })
            .await?;
        }
        true
    } else {
        false
    };

    // Transcribe
    let transcript_path = work_dir.join("transcript.json");
    let cached = if opts.reuse_work && transcriber.is_some() && has_audio_file {
        load_cached_transcript(&transcript_path, &audio_path, opts.language.as_deref()).await
    } else {
        None
    };
    let transcript = match (transcriber, has_audio_file) {
        _ if cached.is_some() => {
            let tr = cached.unwrap_or_default();
            ctx.progress(
                JobStage::Transcribe,
                100.0,
                format!("{} segmen (memakai ulang)", tr.segments.len()),
            );
            tr
        }
        (Some(t), true) => {
            ctx.progress(JobStage::Transcribe, 0.0, "transkripsi");
            let tr = t
                .transcribe(
                    &ctx.job_id,
                    audio_path.clone(),
                    opts.language.clone(),
                    ctx.sink,
                )
                .await
                .map_err(TattaError::from)?;
            write_json(transcript_path.clone(), &tr).await?;
            ctx.progress(
                JobStage::Transcribe,
                100.0,
                format!("{} segmen", tr.segments.len()),
            );
            tr
        }
        _ => {
            ctx.progress(JobStage::Transcribe, 100.0, "dilewati");
            Transcript::default()
        }
    };

    // Curate
    let curated = curator
        .curate(
            CurateRequest {
                job_id: ctx.job_id.clone(),
                proxy_path,
                transcript: transcript.clone(),
                source_duration_ms: source.duration_ms,
                clip_count: opts.clip_count,
                min_clip_secs: opts.min_clip_secs,
                max_clip_secs: opts.max_clip_secs,
                language: opts
                    .language
                    .clone()
                    .or_else(|| transcript.language.clone()),
                extra_instructions: opts.extra_instructions.clone(),
            },
            ctx.sink,
        )
        .await
        .map_err(TattaError::from)?;

    // Jeda ucapan: dipakai untuk snap (Refine) dan membekukan pemilihan pembicara (Reframe).
    let words = all_words(&transcript);
    let silences: Vec<SilenceInterval> = if has_audio_file && (opts.snap || opts.reframe.is_some())
    {
        silence::detect_silence(&audio_path, &SilenceParams::default())
            .await
            .unwrap_or_else(|e| {
                tracing::warn!("deteksi jeda gagal: {e}");
                Vec::new()
            })
    } else {
        Vec::new()
    };

    // Refine
    let candidates = if opts.snap {
        ctx.progress(
            JobStage::Refine,
            0.0,
            "menyelaraskan batas klip dengan jeda ucapan",
        );
        let (min_ms, max_ms) = (
            u64::from(opts.min_clip_secs) * 1000,
            u64::from(opts.max_clip_secs) * 1000,
        );
        let refined = curated
            .iter()
            .map(|c| {
                silence::snap_clip(
                    c,
                    &silences,
                    &words,
                    source.duration_ms,
                    min_ms,
                    max_ms,
                    &SnapParams::default(),
                )
            })
            .collect();
        ctx.progress(
            JobStage::Refine,
            100.0,
            format!("{} jeda terdeteksi", silences.len()),
        );
        refined
    } else {
        curated
    };
    write_json(out_dir.join("candidates.json"), &candidates).await?;

    // Reframe + Render per klip
    let mut outputs = Vec::new();
    if opts.render {
        let total = candidates.len();
        let burn = opts.subtitles && !words.is_empty();
        if opts.subtitles && words.is_empty() {
            tracing::warn!("subtitle diminta tetapi transkrip kosong; subtitle dilewati");
        }
        // Dimensi keluaran = dimensi PlayRes subtitle.
        let (out_w, out_h) = opts
            .reframe
            .as_ref()
            .map_or((source.width, source.height), |r| (r.out_w, r.out_h));

        for (i, clip) in candidates.iter().enumerate() {
            let out = out_dir.join(cut::clip_filename(i + 1, &clip.title));
            let label = format!("{}/{}: {}", i + 1, total, clip.title);

            // Reframe
            let plan = match &opts.reframe {
                None => None,
                Some(rc) => {
                    let msg = format!("reframe {label}");
                    ctx.emit(JobStage::Reframe, 0.0, &msg, Some(&clip.id));
                    let analysis = match (rc.mode, detector.as_deref_mut()) {
                        (tatta_types::ReframeMode::BlurFit, _) => None,
                        (_, Some(det)) => Some(
                            analyze_clip(
                                &source,
                                clip.start_ms,
                                clip.end_ms,
                                &silences,
                                det,
                                rc,
                                |p| {
                                    ctx.emit(JobStage::Reframe, p, &msg, Some(&clip.id));
                                },
                            )
                            .await?,
                        ),
                        (_, None) => {
                            tracing::warn!("tidak ada detektor wajah; memakai blur-fit");
                            None
                        }
                    };
                    let plan = analysis.map_or(ReframePlan::BlurFit, |a| {
                        tracing::info!("{}: cakupan subjek {:.0}%", clip.id, a.coverage * 100.0);
                        a.plan
                    });
                    ctx.emit(JobStage::Reframe, 100.0, &msg, Some(&clip.id));
                    Some(plan)
                }
            };

            // Subtitle
            let ass_path = if burn {
                let ass = build_ass(
                    &words,
                    clip.start_ms,
                    clip.end_ms,
                    &AssOptions {
                        play_w: out_w,
                        play_h: out_h,
                        style: opts.subtitle_style.clone(),
                    },
                );
                let p = work_dir.join(format!("{}.ass", clip.id));
                tokio::fs::write(&p, ass).await?;
                Some(p)
            } else {
                None
            };
            let sub_name = ass_path
                .as_deref()
                .map(cut::subtitle_filter_name)
                .transpose()?;
            let sub = sub_name.as_deref();

            let graph: Option<VideoGraph> = match &plan {
                Some(ReframePlan::Crop(path)) => Some(crop_graph(path, out_w, out_h, sub)),
                Some(ReframePlan::BlurFit) => Some(blurfit_graph(out_w, out_h, sub)),
                None => plain_graph(sub),
            };

            let msg = format!("merender {label}");
            ctx.emit(JobStage::Render, 0.0, &msg, Some(&clip.id));
            cut::cut_clip(
                &source.path,
                clip,
                &out,
                graph.as_ref(),
                ass_path.as_deref().and_then(std::path::Path::parent),
                |p| ctx.emit(JobStage::Render, p, &msg, Some(&clip.id)),
            )
            .await?;
            outputs.push(out);
        }
    }

    Ok(ClipJobResult {
        source,
        transcript,
        candidates,
        outputs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tatta_testkit::CollectingSink;

    #[test]
    fn progress_reaches_sink() {
        let sink = CollectingSink::default();
        let ctx = JobContext {
            job_id: "j1".into(),
            sink: &sink,
        };
        ctx.progress(JobStage::Ingest, 50.0, "mengunduh");
        let events = sink.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].stage, JobStage::Ingest);
    }
}
