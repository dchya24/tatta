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
        reuse_work: false,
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

#[tokio::test]
async fn reuse_work_skips_transcription_when_fresh() {
    if !ffmpeg_has("-encoders", "libx264") {
        return;
    }
    let dir = tmp("reuse");
    let input = make_source(&dir, false);
    let seg = |text: &str| Transcript {
        language: Some("id".into()),
        segments: vec![TranscriptSegment {
            start_ms: 2_500,
            end_ms: 4_400,
            text: text.into(),
            words: words(),
        }],
    };
    let sink = CollectingSink::default();
    let ctx = JobContext {
        job_id: "e2e".into(),
        sink: &sink,
    };
    let mut opts = options(&dir, input, false, None);
    opts.render = false;
    opts.language = Some("id".into());
    let curator = FakeCurator {
        clips: vec![candidate()],
    };

    let first = FakeTranscriber {
        transcript: seg("pertama"),
    };
    run_clip_job(&ctx, &opts, &curator, Some(&first), None)
        .await
        .unwrap();

    // Tanpa reuse: transkriber kedua dipakai.
    let second = FakeTranscriber {
        transcript: seg("kedua"),
    };
    let r = run_clip_job(&ctx, &opts, &curator, Some(&second), None)
        .await
        .unwrap();
    assert_eq!(r.transcript.segments[0].text, "kedua");

    // Dengan reuse: transkrip cache ("kedua") dipakai, transkriber ketiga diabaikan.
    opts.reuse_work = true;
    let third = FakeTranscriber {
        transcript: seg("ketiga"),
    };
    let r = run_clip_job(&ctx, &opts, &curator, Some(&third), None)
        .await
        .unwrap();
    assert_eq!(r.transcript.segments[0].text, "kedua");

    // Bahasa berbeda membatalkan cache.
    opts.language = Some("en".into());
    let r = run_clip_job(&ctx, &opts, &curator, Some(&third), None)
        .await
        .unwrap();
    assert_eq!(r.transcript.segments[0].text, "ketiga");
    let _ = std::fs::remove_dir_all(&dir);
}
