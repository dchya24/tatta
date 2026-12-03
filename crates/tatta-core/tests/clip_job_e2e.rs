//! E2E tanpa jaringan: video sintetis (ffmpeg lavfi) + FakeCurator + FakeTranscriber +
//! detektor wajah skrip. Dilewati bila ffmpeg tidak punya libx264.

use std::path::{Path, PathBuf};
use std::process::Command;

use tatta_core::pipeline::{ClipJobOptions, JobContext, run_clip_job};
use tatta_core::reframe::analyze::ReframeConfig;
use tatta_core::vision::detect::{FaceBox, FaceDetector};
use tatta_core::vision::frame::Frame;
use tatta_testkit::{CollectingSink, FakeCurator, FakeTranscriber};
use tatta_types::{
    ClipCandidate, JobStage, ProxyProfile, ReframeMode, SubtitleStyle, TattaResult, Transcript,
    TranscriptSegment, WordTimestamp,
};

fn ffmpeg_has(kind: &str, name: &str) -> bool {
    Command::new("ffmpeg")
        .args(["-hide_banner", kind])
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).contains(name))
        .unwrap_or(false)
}

fn tmp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("tatta-e2e-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// 12 dtk 640x360. `ramp` = gradien luma horizontal statis (untuk memverifikasi pan crop).
fn make_source(dir: &Path, ramp: bool) -> PathBuf {
    let input = dir.join("src.mp4");
    let video = if ramp {
        "nullsrc=s=640x360:r=25,geq=lum='X*255/W':cb=128:cr=128"
    } else {
        "testsrc=size=640x360:rate=25"
    };
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", video])
        .args(["-f", "lavfi", "-i", "sine=frequency=440"])
        .args([
            "-t",
            "12",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-shortest",
        ])
        .arg(&input)
        .status()
        .unwrap();
    assert!(status.success());
    input
}

/// Detektor palsu: satu wajah yang bergeser dari x=0.25 ke x=0.75 selama `span_ms`.
struct SweepDetector {
    span_ms: u64,
}

impl FaceDetector for SweepDetector {
    fn detect(&mut self, frame: &Frame) -> TattaResult<Vec<FaceBox>> {
        let f = (frame.t_ms as f32 / self.span_ms as f32).clamp(0.0, 1.0);
        let cx = 0.25 + 0.5 * f;
        Ok(vec![FaceBox {
            x: cx - 0.05,
            y: 0.3,
            w: 0.1,
            h: 0.2,
            score: 0.95,
        }])
    }
}

struct NoFaces;

impl FaceDetector for NoFaces {
    fn detect(&mut self, _: &Frame) -> TattaResult<Vec<FaceBox>> {
        Ok(vec![])
    }
}

fn words() -> Vec<WordTimestamp> {
    ["Halo", "semua", "selamat", "datang"]
        .iter()
        .enumerate()
        .map(|(i, t)| WordTimestamp {
            text: (*t).into(),
            start_ms: 2_500 + i as u64 * 500,
            end_ms: 2_900 + i as u64 * 500,
        })
        .collect()
}

fn options(
    dir: &Path,
    input: PathBuf,
    subtitles: bool,
    reframe: Option<ReframeConfig>,
) -> ClipJobOptions {
    ClipJobOptions {
        input,
        out_dir: dir.join("out"),
        clip_count: 1,
        min_clip_secs: 1,
        max_clip_secs: 90,
        language: None,
        extra_instructions: None,
        proxy: ProxyProfile::default(),
        snap: true,
        subtitles,
        subtitle_style: SubtitleStyle::default(),
        reframe,
        render: true,
        resume: false,
        curator_id: String::new(),
        transcriber_id: String::new(),
        encoder: tatta_core::media::encoder::VideoEncoder::Software,
    }
}

fn candidate() -> ClipCandidate {
    ClipCandidate {
        id: "clip-01".into(),
        title: "Tes Klip!".into(),
        reason: "r".into(),
        score: 0.9,
        start_ms: 2_000,
        end_ms: 6_000,
    }
}

/// Luma rata-rata satu frame pada waktu `t` (detik) dari video keluaran.
fn mean_luma_at(video: &Path, t: f32) -> u8 {
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", &t.to_string(), "-i"])
        .arg(video)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=1:1,format=gray",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "ekstraksi frame gagal");
    out.stdout[0]
}

#[tokio::test]
async fn m2_pipeline_with_subtitles_no_reframe() {
    if !ffmpeg_has("-encoders", "libx264") {
        eprintln!("ffmpeg/libx264 tidak tersedia, tes dilewati");
        return;
    }
    let burn = ffmpeg_has("-filters", " ass ");
    let dir = tmp("m2");
    let input = make_source(&dir, false);

    let words = words();
    let transcript = Transcript {
        language: Some("id".into()),
        segments: vec![TranscriptSegment {
            start_ms: 2_500,
            end_ms: 4_400,
            text: "Halo semua selamat datang".into(),
            words: words.clone(),
        }],
    };
    let sink = CollectingSink::default();
    let ctx = JobContext {
        job_id: "e2e".into(),
        sink: &sink,
        store: None,
    };
    let opts = options(&dir, input, burn, None);
    let curator = FakeCurator {
        clips: vec![candidate()],
    };
    let transcriber = FakeTranscriber { transcript };

    let result = run_clip_job(&ctx, &opts, &curator, Some(&transcriber), None)
        .await
        .unwrap();

    assert_eq!(result.outputs.len(), 1);
    assert!(result.outputs[0].ends_with("01_tes-klip.mp4"));
    let work = opts.out_dir.join("work");
    for f in ["proxy.mp4", "audio.wav", "transcript.json"] {
        assert!(work.join(f).is_file(), "{f} tidak ada");
    }
    assert!(opts.out_dir.join("candidates.json").is_file());

    let c = &result.candidates[0];
    assert!(c.end_ms <= result.source.duration_ms && c.end_ms > c.start_ms);
    if burn {
        let ass = std::fs::read_to_string(work.join("clip-01.ass")).unwrap();
        assert!(ass.contains("Dialogue:") && ass.contains("Halo"), "{ass}");
    }
    let out = tatta_core::ingest::local::probe(&result.outputs[0])
        .await
        .unwrap();
    assert_eq!((out.width, out.height), (640, 360)); // tanpa reframe: rasio sumber
    assert!(out.duration_ms.abs_diff(c.end_ms - c.start_ms) < 400);

    let stages: Vec<_> = sink.events().iter().map(|e| e.stage).collect();
    for s in [
        JobStage::Ingest,
        JobStage::Prepare,
        JobStage::Transcribe,
        JobStage::Refine,
        JobStage::Render,
    ] {
        assert!(stages.contains(&s), "stage {s:?} tidak muncul");
    }
    assert!(!stages.contains(&JobStage::Reframe));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn pipeline_without_transcriber_skips_subtitles() {
    if !ffmpeg_has("-encoders", "libx264") {
        return;
    }
    let dir = tmp("nt");
    let input = make_source(&dir, false);
    let sink = CollectingSink::default();
    let ctx = JobContext {
        job_id: "e2e".into(),
        sink: &sink,
        store: None,
    };
    let opts = options(&dir, input, true, None); // subtitle diminta, tanpa transkrip
    let curator = FakeCurator {
        clips: vec![candidate()],
    };

    let result = run_clip_job(&ctx, &opts, &curator, None, None)
        .await
        .unwrap();
    assert_eq!(result.outputs.len(), 1);
    assert!(result.transcript.segments.is_empty());
    assert!(!opts.out_dir.join("work/clip-01.ass").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn reframe_crop_follows_subject_and_outputs_9x16() {
    if !ffmpeg_has("-encoders", "libx264") {
        return;
    }
    let dir = tmp("crop");
    let input = make_source(&dir, true);
    let sink = CollectingSink::default();
    let ctx = JobContext {
        job_id: "e2e".into(),
        sink: &sink,
        store: None,
    };
    let opts = options(
        &dir,
        input,
        false,
        Some(ReframeConfig {
            mode: ReframeMode::Crop,
            ..ReframeConfig::default()
        }),
    );
    let curator = FakeCurator {
        clips: vec![candidate()],
    };
    let mut det = SweepDetector { span_ms: 4_000 };

    let result = run_clip_job(&ctx, &opts, &curator, None, Some(&mut det))
        .await
        .unwrap();

    let out = tatta_core::ingest::local::probe(&result.outputs[0])
        .await
        .unwrap();
    assert_eq!((out.width, out.height), (1080, 1920));
    assert!(
        out.duration_ms.abs_diff(4_000) < 400,
        "durasi {}",
        out.duration_ms
    );

    // Sumber = gradien luma horizontal statis → luma crop naik bila crop bergeser ke kanan.
    let (first, last) = (
        mean_luma_at(&result.outputs[0], 0.2),
        mean_luma_at(&result.outputs[0], 3.7),
    );
    assert!(
        last > first + 60,
        "crop tidak mengikuti subjek: awal {first}, akhir {last}"
    );

    let stages: Vec<_> = sink.events().iter().map(|e| e.stage).collect();
    assert!(stages.contains(&JobStage::Reframe));
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn auto_mode_without_faces_falls_back_to_blur_fit() {
    if !ffmpeg_has("-encoders", "libx264") {
        return;
    }
    let dir = tmp("blur");
    let input = make_source(&dir, false);
    let sink = CollectingSink::default();
    let ctx = JobContext {
        job_id: "e2e".into(),
        sink: &sink,
        store: None,
    };
    let opts = options(&dir, input, false, Some(ReframeConfig::default())); // Auto
    let curator = FakeCurator {
        clips: vec![candidate()],
    };
    let mut det = NoFaces;

    let result = run_clip_job(&ctx, &opts, &curator, None, Some(&mut det))
        .await
        .unwrap();
    let out = tatta_core::ingest::local::probe(&result.outputs[0])
        .await
        .unwrap();
    assert_eq!((out.width, out.height), (1080, 1920));
    assert!(out.has_audio, "blur-fit harus mempertahankan audio");
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn reframe_without_detector_uses_blur_fit_with_subtitles() {
    if !ffmpeg_has("-encoders", "libx264") || !ffmpeg_has("-filters", " ass ") {
        return;
    }
    let dir = tmp("blursub");
    let input = make_source(&dir, false);
    let transcript = Transcript {
        language: None,
        segments: vec![TranscriptSegment {
            start_ms: 2_500,
            end_ms: 4_400,
            text: "x".into(),
            words: words(),
        }],
    };
    let sink = CollectingSink::default();
    let ctx = JobContext {
        job_id: "e2e".into(),
        sink: &sink,
        store: None,
    };
    let opts = options(&dir, input, true, Some(ReframeConfig::default()));
    let curator = FakeCurator {
        clips: vec![candidate()],
    };
    let transcriber = FakeTranscriber { transcript };

    let result = run_clip_job(&ctx, &opts, &curator, Some(&transcriber), None)
        .await
        .unwrap();
    let out = tatta_core::ingest::local::probe(&result.outputs[0])
        .await
        .unwrap();
    assert_eq!((out.width, out.height), (1080, 1920));
    let ass = std::fs::read_to_string(opts.out_dir.join("work/clip-01.ass")).unwrap();
    assert!(ass.contains("PlayResX: 1080") && ass.contains("PlayResY: 1920"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Curator yang selalu gagal: membuktikan kurasi tidak dipanggil saat resume dari checkpoint.
struct FailingCurator;

#[async_trait::async_trait]
impl tatta_ai::ClipCuratorProvider for FailingCurator {
    fn capabilities(&self) -> tatta_ai::ProviderCapabilities {
        tatta_ai::ProviderCapabilities {
            native_video: true,
            native_audio: true,
            max_context_tokens: 1,
        }
    }

    async fn curate(
        &self,
        _req: tatta_ai::CurateRequest,
        _progress: &dyn tatta_types::ProgressSink,
    ) -> Result<Vec<ClipCandidate>, tatta_ai::AiError> {
        Err(tatta_ai::AiError::Network(
            "curator tidak boleh dipanggil".into(),
        ))
    }
}

fn transcript_with(text: &str) -> Transcript {
    Transcript {
        language: Some("id".into()),
        segments: vec![TranscriptSegment {
            start_ms: 2_500,
            end_ms: 4_400,
            text: text.into(),
            words: words(),
        }],
    }
}

#[tokio::test]
async fn resume_skips_unchanged_stages_and_invalidates_on_change() {
    use tatta_core::store::SqliteStore;
    if !ffmpeg_has("-encoders", "libx264") {
        return;
    }
    let dir = tmp("resume");
    let input = make_source(&dir, false);
    let store = SqliteStore::open_in_memory().unwrap();
    let sink = CollectingSink::default();
    let ctx = JobContext {
        job_id: "e2e".into(),
        sink: &sink,
        store: Some(&store),
    };
    let mut opts = options(&dir, input, false, None);
    opts.render = false;
    opts.language = Some("id".into());
    let fake = FakeCurator {
        clips: vec![candidate()],
    };

    // Job baru: semuanya dikerjakan dan di-checkpoint.
    let t1 = FakeTranscriber {
        transcript: transcript_with("pertama"),
    };
    run_clip_job(&ctx, &opts, &fake, Some(&t1), None)
        .await
        .unwrap();

    // Tanpa resume: checkpoint dibuang, transkriber baru dipakai.
    let t2 = FakeTranscriber {
        transcript: transcript_with("kedua"),
    };
    let r = run_clip_job(&ctx, &opts, &fake, Some(&t2), None)
        .await
        .unwrap();
    assert_eq!(r.transcript.segments[0].text, "kedua");

    // Resume: transkrip DAN kurasi diambil dari checkpoint; curator yang gagal tak dipanggil.
    opts.resume = true;
    let t3 = FakeTranscriber {
        transcript: transcript_with("ketiga"),
    };
    let r = run_clip_job(&ctx, &opts, &FailingCurator, Some(&t3), None)
        .await
        .unwrap();
    assert_eq!(r.transcript.segments[0].text, "kedua");
    assert_eq!(r.candidates.len(), 1);

    // Bahasa berubah: transkripsi dan kurasi diulang.
    opts.language = Some("en".into());
    let r = run_clip_job(&ctx, &opts, &fake, Some(&t3), None)
        .await
        .unwrap();
    assert_eq!(r.transcript.segments[0].text, "ketiga");
    assert!(
        run_clip_job(&ctx, &opts, &FailingCurator, Some(&t3), None)
            .await
            .is_ok()
    );

    // Jumlah klip berubah: transkrip dipakai ulang, tetapi kurasi harus diulang (gagal di sini).
    opts.clip_count = 2;
    let err = run_clip_job(&ctx, &opts, &FailingCurator, Some(&t3), None)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("curator tidak boleh dipanggil"),
        "{err}"
    );
    let job = tatta_core::store::JobStore::job(&store, "e2e")
        .unwrap()
        .unwrap();
    assert_eq!(job.status, tatta_types::JobStatus::Failed);
    assert!(job.error.unwrap_or_default().contains("curator"));

    // Ganti identitas curator (model) juga membatalkan kurasi tersimpan.
    opts.clip_count = 3;
    opts.curator_id = "model-a".into();
    run_clip_job(&ctx, &opts, &fake, Some(&t3), None)
        .await
        .unwrap();
    opts.curator_id = "model-b".into();
    assert!(
        run_clip_job(&ctx, &opts, &FailingCurator, Some(&t3), None)
            .await
            .is_err()
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn resume_skips_already_rendered_clips_and_rerenders_on_change() {
    use tatta_core::store::SqliteStore;
    if !ffmpeg_has("-encoders", "libx264") {
        return;
    }
    let dir = tmp("resume-render");
    let input = make_source(&dir, false);
    let store = SqliteStore::open_in_memory().unwrap();
    let sink = CollectingSink::default();
    let ctx = JobContext {
        job_id: "e2e".into(),
        sink: &sink,
        store: Some(&store),
    };
    let mut opts = options(&dir, input, false, None);
    let fake = FakeCurator {
        clips: vec![candidate()],
    };
    let rendered = |sink: &CollectingSink| {
        sink.events()
            .iter()
            .filter(|e| e.stage == JobStage::Render && e.message.starts_with("merender"))
            .count()
    };

    let first = run_clip_job(&ctx, &opts, &fake, None, None).await.unwrap();
    assert!(rendered(&sink) > 0);
    let out = first.outputs[0].clone();
    let rendered_before = rendered(&sink);

    // Resume dengan semua masukan sama: klip tidak dirender ulang.
    opts.resume = true;
    let second = run_clip_job(&ctx, &opts, &FailingCurator, None, None)
        .await
        .unwrap();
    assert_eq!(second.outputs, vec![out.clone()]);
    assert_eq!(rendered(&sink), rendered_before, "klip dirender ulang");

    // File keluaran hilang: dirender ulang meski checkpoint ada.
    std::fs::remove_file(&out).unwrap();
    run_clip_job(&ctx, &opts, &FailingCurator, None, None)
        .await
        .unwrap();
    assert!(out.is_file());
    assert!(rendered(&sink) > rendered_before);

    // Opsi render berubah (preset subtitle/reframe): dirender ulang.
    let before = rendered(&sink);
    opts.reframe = Some(ReframeConfig {
        mode: ReframeMode::BlurFit,
        ..ReframeConfig::default()
    });
    run_clip_job(&ctx, &opts, &FailingCurator, None, None)
        .await
        .unwrap();
    assert!(rendered(&sink) > before);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Encoder hardware yang gagal (mis. tanpa GPU) harus jatuh ke software, bukan menggagalkan job.
#[tokio::test]
async fn forced_hardware_encoder_falls_back_to_software() {
    if !ffmpeg_has("-encoders", "libx264") {
        return;
    }
    let dir = tmp("hwfallback");
    let input = make_source(&dir, false);
    let sink = CollectingSink::default();
    let ctx = JobContext {
        job_id: "e2e".into(),
        sink: &sink,
        store: None,
    };
    let mut opts = options(&dir, input, false, None);
    opts.encoder = tatta_core::media::encoder::VideoEncoder::Nvenc;
    let curator = FakeCurator {
        clips: vec![candidate()],
    };
    let result = run_clip_job(&ctx, &opts, &curator, None, None)
        .await
        .unwrap();
    assert_eq!(result.outputs.len(), 1);
    assert!(result.outputs[0].is_file());
    let _ = std::fs::remove_dir_all(&dir);
}
