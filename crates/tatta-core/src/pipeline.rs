//! Orkestrator pipeline: state machine bertipe (PRD §3.1, §5).
//!
//! M3: Ingest → Prepare → Transcribe → Curate → Refine → Reframe → Render (9:16 + subtitle).
//! Checkpoint SQLite dan resume menyusul di M4.

use std::path::{Path, PathBuf};

use tatta_ai::{ClipCuratorProvider, CurateRequest, TranscriptionProvider};
use tatta_types::{
    ClipCandidate, JobId, JobProgressEvent, JobStage, JobStatus, ProgressSink, ProxyProfile,
    SourceVideo, SubtitleStyle, TattaError, TattaResult, Transcript, WordTimestamp,
};

use crate::media::encoder::VideoEncoder;
use crate::media::silence::{self, SilenceInterval, SilenceParams, SnapParams};
use crate::media::{audio, compress};
use crate::reframe::analyze::{ReframeConfig, ReframePlan, analyze_clip};
use crate::reframe::filter::{VideoGraph, blurfit_graph, crop_graph, plain_graph};
use crate::render::subtitle::{AssOptions, build_ass};
use crate::store::{JobStore, fingerprint};
use crate::vision::detect::FaceDetector;
use crate::{ingest, render::cut};

/// Konteks yang dibawa antar stage.
pub struct JobContext<'a> {
    pub job_id: JobId,
    pub sink: &'a dyn ProgressSink,
    /// Penyimpanan checkpoint untuk resume (PRD F-12); `None` = tanpa checkpoint.
    pub store: Option<&'a dyn JobStore>,
}

impl JobContext<'_> {
    pub fn progress(&self, stage: JobStage, percent: f32, message: impl Into<String>) {
        self.emit(stage, percent, message, None);
    }

    /// Payload checkpoint bila `resume` aktif dan fingerprint-nya sama dengan yang tersimpan.
    fn cp_load(&self, resume: bool, stage: JobStage, key: &str, fp: &str) -> Option<String> {
        let store = self.store.filter(|_| resume)?;
        match store.load(&self.job_id, stage, key) {
            Ok(Some(c)) if c.fingerprint == fp => Some(c.payload),
            Ok(_) => None,
            Err(e) => {
                tracing::warn!("gagal membaca checkpoint {stage:?}: {e}");
                None
            }
        }
    }

    /// Menyimpan checkpoint; kegagalan hanya diperingatkan karena tidak menggagalkan job.
    fn cp_save(&self, stage: JobStage, key: &str, fp: &str, payload: &str) {
        if let Some(store) = self.store
            && let Err(e) = store.save(&self.job_id, stage, key, fp, payload)
        {
            tracing::warn!("gagal menyimpan checkpoint {stage:?}: {e}");
        }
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
    /// Lanjutkan job dari checkpoint di `JobContext::store`: stage yang masukannya tidak berubah
    /// (fingerprint sama) dilewati, termasuk kurasi Gemini dan klip yang sudah dirender.
    /// `false` = job baru; checkpoint lama dihapus.
    pub resume: bool,
    /// Identitas curator (mis. nama model); ikut fingerprint kurasi agar ganti model tidak
    /// memakai hasil lama saat resume.
    pub curator_id: String,
    /// Identitas transcriber (mis. nama model whisper); ikut fingerprint transkripsi.
    pub transcriber_id: String,
    /// Encoder video untuk render; bila gagal, render diulang dengan software (libx264).
    pub encoder: VideoEncoder,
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

async fn write_json<T: serde::Serialize>(path: PathBuf, value: &T) -> TattaResult<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| io_err("serialisasi", e))?;
    tokio::fs::write(path, bytes).await?;
    Ok(())
}

fn all_words(t: &Transcript) -> Vec<WordTimestamp> {
    t.segments.iter().flat_map(|s| s.words.clone()).collect()
}

/// Pengaturan render satu klip.
pub struct RenderSettings<'a> {
    /// `None` = pertahankan rasio sumber.
    pub reframe: Option<&'a ReframeConfig>,
    pub subtitle_style: &'a SubtitleStyle,
    /// Bakar subtitle dari `ClipRenderJob::words`.
    pub burn: bool,
    /// Encoder pilihan; bila gagal, render diulang dengan software.
    pub encoder: VideoEncoder,
}

/// Masukan untuk `render_clip`.
pub struct ClipRenderJob<'a> {
    pub source: &'a SourceVideo,
    pub clip: &'a ClipCandidate,
    pub out: &'a Path,
    /// Folder tempat file ASS sementara (`<clip.id>.ass`) ditulis.
    pub ass_dir: &'a Path,
    /// Kata transkrip (absolut); yang di luar rentang klip diabaikan.
    pub words: &'a [WordTimestamp],
    /// Jeda ucapan untuk analisis reframe (boleh kosong).
    pub silences: &'a [SilenceInterval],
    /// Label untuk pesan progres, mis. `1/3: Judul`.
    pub label: &'a str,
    pub settings: &'a RenderSettings<'a>,
}

/// Reframe, subtitle, dan encode satu klip ke `job.out`. Dipakai pipeline dan render ulang di
/// halaman review (PRD F-11).
pub async fn render_clip(
    ctx: &JobContext<'_>,
    job: &ClipRenderJob<'_>,
    mut detector: Option<&mut dyn FaceDetector>,
) -> TattaResult<()> {
    let ClipRenderJob {
        source,
        clip,
        out,
        ass_dir,
        words,
        silences,
        label,
        settings,
    } = job;
    // Dimensi keluaran = dimensi PlayRes subtitle.
    let (out_w, out_h) = settings
        .reframe
        .map_or((source.width, source.height), |r| (r.out_w, r.out_h));

    // Reframe
    let plan = match settings.reframe {
        None => None,
        Some(rc) => {
            let msg = format!("reframe {label}");
            ctx.emit(JobStage::Reframe, 0.0, &msg, Some(&clip.id));
            let analysis = match (rc.mode, detector.take()) {
                (tatta_types::ReframeMode::BlurFit, _) => None,
                (_, Some(det)) => Some(
                    analyze_clip(source, clip.start_ms, clip.end_ms, silences, det, rc, |p| {
                        ctx.emit(JobStage::Reframe, p, &msg, Some(&clip.id));
                    })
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
    let ass_path = if settings.burn {
        let ass = build_ass(
            words,
            clip.start_ms,
            clip.end_ms,
            &AssOptions {
                play_w: out_w,
                play_h: out_h,
                style: settings.subtitle_style.clone(),
            },
        );
        let p = ass_dir.join(format!("{}.ass", clip.id));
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
    let mut encoder = settings.encoder;
    loop {
        let res = cut::cut_clip(
            &source.path,
            clip,
            out,
            graph.as_ref(),
            encoder,
            ass_path.as_deref().and_then(std::path::Path::parent),
            |p| ctx.emit(JobStage::Render, p, &msg, Some(&clip.id)),
        )
        .await;
        match res {
            Ok(()) => break,
            Err(e) if encoder != VideoEncoder::Software => {
                tracing::warn!("encoder {encoder:?} gagal ({e}); mengulang dengan software");
                encoder = VideoEncoder::Software;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Menjalankan pipeline. Membatalkan future ini juga mematikan subprocess FFmpeg/whisper.
/// `transcriber = None` melewati transkripsi (tanpa subtitle; snap hanya berbasis jeda).
/// `detector = None` membuat reframe memakai blur-fit (tanpa crop mengikuti wajah).
///
/// Dengan `ctx.store`, status job dicatat (`Running` → `Succeeded`/`Failed`/`Cancelled`) dan tiap
/// stage menyimpan checkpoint. Jika future di-drop (pembatalan), status tetap `Running`; itu
/// berarti job terputus dan bisa dilanjutkan dengan `opts.resume`.
pub async fn run_clip_job(
    ctx: &JobContext<'_>,
    opts: &ClipJobOptions,
    curator: &dyn ClipCuratorProvider,
    transcriber: Option<&dyn TranscriptionProvider>,
    detector: Option<&mut dyn FaceDetector>,
) -> TattaResult<ClipJobResult> {
    if let Some(store) = ctx.store
        && let Err(e) = store.begin(&ctx.job_id, &opts.input.to_string_lossy(), !opts.resume)
    {
        tracing::warn!("gagal mencatat job: {e}");
    }
    let res = run_clip_job_inner(ctx, opts, curator, transcriber, detector).await;
    if let Some(store) = ctx.store {
        let (status, error) = match &res {
            Ok(_) => (JobStatus::Succeeded, None),
            Err(TattaError::Cancelled) => (JobStatus::Cancelled, None),
            Err(e) => (JobStatus::Failed, Some(e.to_string())),
        };
        if let Err(e) = store.finish(&ctx.job_id, status, error.as_deref()) {
            tracing::warn!("gagal memperbarui status job: {e}");
        }
    }
    res
}

async fn run_clip_job_inner(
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

    // Fingerprint masukan: berubah bila file sumber atau opsi yang relevan berubah.
    let meta = tokio::fs::metadata(&input).await?;
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis());
    let prepare_fp = fingerprint(&[
        &input.to_string_lossy(),
        &meta.len().to_string(),
        &mtime_ms.to_string(),
        &format!("{:?}", opts.proxy),
    ]);

    // Prepare: proxy untuk AI + audio WAV untuk Whisper dan deteksi jeda
    let proxy_path = work_dir.join("proxy.mp4");
    let audio_path = work_dir.join("audio.wav");
    let has_audio_file = source.has_audio;
    let prepare_cached = ctx
        .cp_load(opts.resume, JobStage::Prepare, "", &prepare_fp)
        .is_some()
        && proxy_path.is_file()
        && (!has_audio_file || audio_path.is_file());
    if prepare_cached {
        ctx.progress(
            JobStage::Prepare,
            100.0,
            "memakai proxy dan audio tersimpan",
        );
    } else {
        ctx.progress(JobStage::Prepare, 0.0, "membuat proxy analisis");
        compress::build_proxy(&source, &proxy_path, &opts.proxy, |p| {
            ctx.progress(JobStage::Prepare, p * 0.8, "membuat proxy analisis");
        })
        .await?;
        if has_audio_file {
            audio::extract_audio(&source, &audio_path, |p| {
                ctx.progress(JobStage::Prepare, 80.0 + p * 0.2, "mengekstrak audio");
            })
            .await?;
        }
        ctx.cp_save(JobStage::Prepare, "", &prepare_fp, "ok");
    }

    // Transcribe
    let transcript_path = work_dir.join("transcript.json");
    let language_key = opts.language.as_deref().unwrap_or("auto");
    let transcribe_fp = fingerprint(&[
        &prepare_fp,
        language_key,
        if transcriber.is_some() {
            "whisper"
        } else {
            "none"
        },
        &opts.transcriber_id,
    ]);
    let cached = if transcriber.is_some() && has_audio_file {
        ctx.cp_load(opts.resume, JobStage::Transcribe, "", &transcribe_fp)
            .and_then(|p| serde_json::from_str::<Transcript>(&p).ok())
    } else {
        None
    };
    let transcript = match (cached, transcriber, has_audio_file) {
        (Some(tr), _, _) => {
            ctx.progress(
                JobStage::Transcribe,
                100.0,
                format!("{} segmen (hasil tersimpan)", tr.segments.len()),
            );
            tr
        }
        (None, Some(t), true) => {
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
            if let Ok(json) = serde_json::to_string(&tr) {
                ctx.cp_save(JobStage::Transcribe, "", &transcribe_fp, &json);
            }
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
    let curate_fp = fingerprint(&[
        &transcribe_fp,
        &opts.clip_count.to_string(),
        &opts.min_clip_secs.to_string(),
        &opts.max_clip_secs.to_string(),
        opts.extra_instructions.as_deref().unwrap_or(""),
        &opts.curator_id,
    ]);
    let cached_curation = ctx
        .cp_load(opts.resume, JobStage::Curate, "", &curate_fp)
        .and_then(|p| serde_json::from_str::<Vec<ClipCandidate>>(&p).ok());
    let curated = if let Some(c) = cached_curation {
        ctx.progress(
            JobStage::Curate,
            100.0,
            format!("{} kandidat klip (hasil tersimpan)", c.len()),
        );
        c
    } else {
        let c = curator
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
        if let Ok(json) = serde_json::to_string(&c) {
            ctx.cp_save(JobStage::Curate, "", &curate_fp, &json);
        }
        c
    };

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

        // Semua yang memengaruhi tampilan keluaran ikut fingerprint klip.
        let render_cfg = format!(
            "{:?}|{:?}|{burn}|{}",
            opts.reframe,
            opts.subtitle_style,
            detector.is_some()
        );

        for (i, clip) in candidates.iter().enumerate() {
            let out = out_dir.join(cut::clip_filename(i + 1, &clip.title));
            let label = format!("{}/{}: {}", i + 1, total, clip.title);

            let clip_fp = fingerprint(&[
                &curate_fp,
                &clip.id,
                &clip.start_ms.to_string(),
                &clip.end_ms.to_string(),
                &clip.title,
                &render_cfg,
            ]);
            if let Some(saved) = ctx.cp_load(opts.resume, JobStage::Render, &clip.id, &clip_fp)
                && std::path::Path::new(&saved).is_file()
            {
                ctx.emit(
                    JobStage::Render,
                    100.0,
                    format!("klip sudah dirender: {label}"),
                    Some(&clip.id),
                );
                outputs.push(PathBuf::from(saved));
                continue;
            }

            render_clip(
                ctx,
                &ClipRenderJob {
                    source: &source,
                    clip,
                    out: &out,
                    ass_dir: &work_dir,
                    words: &words,
                    silences: &silences,
                    label: &label,
                    settings: &RenderSettings {
                        reframe: opts.reframe.as_ref(),
                        subtitle_style: &opts.subtitle_style,
                        burn,
                        encoder: opts.encoder,
                    },
                },
                // Reborrow pendek: mempersempit umur objek trait agar loop bisa meminjam ulang.
                detector.as_mut().map(|d| &mut **d as &mut dyn FaceDetector),
            )
            .await?;
            ctx.cp_save(JobStage::Render, &clip.id, &clip_fp, &out.to_string_lossy());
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
            store: None,
        };
        ctx.progress(JobStage::Ingest, 50.0, "mengunduh");
        let events = sink.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].stage, JobStage::Ingest);
    }
}
