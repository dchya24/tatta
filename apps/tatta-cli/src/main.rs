use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use tatta_ai::{AiError, DEFAULT_MODEL, GeminiProvider, TranscriptionProvider};
use tatta_core::ingest::youtube::{self, DEFAULT_YTDLP_BIN, YtDlp};
use tatta_core::media::encoder::{self, VideoEncoder};
use tatta_core::pipeline::{ClipJobOptions, JobContext, run_clip_job};
use tatta_core::reframe::analyze::ReframeConfig;
use tatta_core::store::SqliteStore;
use tatta_core::tools::{OPTIONAL_TOOLS, REQUIRED_TOOLS, probe_tool_at};
use tatta_core::transcribe::whisper::WhisperCpp;
use tatta_core::vision::detect::FaceDetector;
use tatta_types::{
    JobProgressEvent, ProgressSink, ProxyProfile, ReframeMode, SubtitlePreset, TattaError,
};

/// Model default; ganti dengan `--model` atau `TATTA_GEMINI_MODEL`.
const DEFAULT_WHISPER_BIN: &str = "whisper-cli";

#[derive(Parser)]
#[command(name = "tatta", version, about = "Tatta dev harness")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Periksa binary eksternal (ffmpeg, ffprobe, yt-dlp).
    Doctor,
    /// Kurasi klip dengan Gemini, transkripsi (whisper.cpp), lalu potong dan bakar subtitle (16:9 sampai M3).
    Clip(Box<ClipArgs>),
    /// Uji API key Gemini dengan satu panggilan kecil (key dibaca dari variabel lingkungan).
    CheckKey(CheckKeyArgs),
}

#[derive(Args)]
struct CheckKeyArgs {
    /// Model yang diuji.
    #[arg(long, env = "TATTA_GEMINI_MODEL", default_value = DEFAULT_MODEL)]
    model: String,
    /// Nama variabel lingkungan yang berisi API key.
    #[arg(long, default_value = "GEMINI_API_KEY")]
    key_env: String,
    /// Tampilkan juga model yang bisa dipakai untuk kurasi.
    #[arg(long)]
    list_models: bool,
}

#[derive(Args)]
struct ClipArgs {
    /// Path file video lokal atau URL YouTube (diunduh dengan yt-dlp).
    input: PathBuf,
    /// Direktori keluaran (klip, candidates.json, work/).
    #[arg(short, long, default_value = "out")]
    out: PathBuf,
    /// Jumlah klip yang diminta.
    #[arg(short = 'n', long, default_value_t = 3)]
    clips: u32,
    /// Durasi minimum klip (detik).
    #[arg(long, default_value_t = 20)]
    min: u32,
    /// Durasi maksimum klip (detik).
    #[arg(long, default_value_t = 90)]
    max: u32,
    /// Bahasa ucapan, mis. "id" atau "en".
    #[arg(long)]
    language: Option<String>,
    /// Instruksi tambahan untuk kurasi.
    #[arg(long)]
    instructions: Option<String>,
    /// Model Gemini.
    #[arg(long, env = "TATTA_GEMINI_MODEL", default_value = DEFAULT_MODEL)]
    model: String,
    /// Nama variabel lingkungan yang berisi API key (key tidak diterima lewat argumen).
    #[arg(long, default_value = "GEMINI_API_KEY")]
    key_env: String,
    /// Model whisper.cpp (file ggml). Tanpa ini, transkripsi dan subtitle dilewati.
    #[arg(long, env = "TATTA_WHISPER_MODEL")]
    whisper_model: Option<PathBuf>,
    /// Binary whisper.cpp.
    #[arg(long, env = "TATTA_WHISPER_BIN", default_value = DEFAULT_WHISPER_BIN)]
    whisper_bin: PathBuf,
    /// Jumlah thread whisper.cpp.
    #[arg(long)]
    whisper_threads: Option<u32>,
    /// Model wajah ONNX (UltraFace RFB-320). Tanpa ini, reframe memakai blur-fit.
    #[arg(long, env = "TATTA_FACE_MODEL")]
    face_model: Option<PathBuf>,
    /// Strategi reframe 9:16.
    #[arg(long, value_enum, default_value = "auto")]
    reframe: ReframeArg,
    /// Jangan reframe: pertahankan rasio video sumber.
    #[arg(long)]
    no_reframe: bool,
    /// Jangan menggeser batas klip ke jeda ucapan.
    #[arg(long)]
    no_snap: bool,
    /// Jangan membakar subtitle (transkrip tetap dipakai untuk kurasi).
    #[arg(long)]
    no_subtitles: bool,
    /// Encoder video render. `auto` memakai hardware bila tersedia dan lolos uji.
    #[arg(long, value_enum, default_value = "auto")]
    encoder: EncoderArg,
    /// Preset gaya subtitle.
    #[arg(long, value_enum, default_value = "classic")]
    subtitle_style: PresetArg,
    /// Hanya kurasi dan tulis candidates.json, tanpa memotong video.
    #[arg(long)]
    no_render: bool,
    /// Lanjutkan dari checkpoint di `<out>/job.db`: stage yang masukannya tidak berubah dilewati
    /// (termasuk kurasi Gemini dan klip yang sudah dirender).
    #[arg(long, alias = "reuse-work")]
    resume: bool,
    /// Tinggi proxy analisis (px).
    #[arg(long, default_value_t = 360)]
    proxy_height: u32,
    /// FPS proxy analisis.
    #[arg(long, default_value_t = 1.0)]
    proxy_fps: f32,
}

#[derive(Clone, Copy, ValueEnum)]
enum EncoderArg {
    Auto,
    Software,
    Nvenc,
    Qsv,
    Amf,
    Videotoolbox,
}

impl EncoderArg {
    async fn resolve(self) -> VideoEncoder {
        match self {
            Self::Auto => {
                let e = encoder::detect_best().await;
                if e != VideoEncoder::Software {
                    eprintln!(
                        "catatan: render memakai encoder hardware {}",
                        e.ffmpeg_name()
                    );
                }
                e
            }
            Self::Software => VideoEncoder::Software,
            Self::Nvenc => VideoEncoder::Nvenc,
            Self::Qsv => VideoEncoder::Qsv,
            Self::Amf => VideoEncoder::Amf,
            Self::Videotoolbox => VideoEncoder::VideoToolbox,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum PresetArg {
    /// Putih, sorotan kuning, outline tebal.
    Classic,
    /// Huruf kapital besar, sorotan hijau.
    Bold,
    /// Kecil dan tipis, sorotan biru muda.
    Minimal,
    /// Teks di atas kotak gelap.
    Boxed,
}

impl From<PresetArg> for SubtitlePreset {
    fn from(a: PresetArg) -> Self {
        match a {
            PresetArg::Classic => SubtitlePreset::Classic,
            PresetArg::Bold => SubtitlePreset::Bold,
            PresetArg::Minimal => SubtitlePreset::Minimal,
            PresetArg::Boxed => SubtitlePreset::Boxed,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
enum ReframeArg {
    /// Crop mengikuti wajah bila cukup terdeteksi, jika tidak blur-fit.
    Auto,
    /// Selalu crop mengikuti subjek.
    Crop,
    /// Video penuh dengan latar blur.
    Blur,
}

impl From<ReframeArg> for ReframeMode {
    fn from(a: ReframeArg) -> Self {
        match a {
            ReframeArg::Auto => ReframeMode::Auto,
            ReframeArg::Crop => ReframeMode::Crop,
            ReframeArg::Blur => ReframeMode::BlurFit,
        }
    }
}

#[cfg(feature = "onnx")]
fn make_detector(model: &std::path::Path) -> Result<Box<dyn FaceDetector>, TattaError> {
    Ok(Box::new(tatta_core::vision::onnx::OnnxFaceDetector::new(
        model,
    )?))
}

#[cfg(not(feature = "onnx"))]
fn make_detector(_: &std::path::Path) -> Result<Box<dyn FaceDetector>, TattaError> {
    Err(TattaError::InvalidInput(
        "CLI dibangun tanpa deteksi wajah; bangun ulang dengan `--features onnx`".into(),
    ))
}

struct StderrSink;

impl ProgressSink for StderrSink {
    fn emit(&self, e: JobProgressEvent) {
        eprintln!("[{:?}] {:>5.1}%  {}", e.stage, e.percent, e.message);
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .with_writer(std::io::stderr)
        .init();

    match Cli::parse().command {
        Command::Doctor => doctor(),
        Command::CheckKey(args) => match check_key(args).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
        Command::Clip(args) => match clip(*args).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        },
    }
}

async fn check_key(a: CheckKeyArgs) -> Result<(), TattaError> {
    let key = std::env::var(&a.key_env)
        .ok()
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| TattaError::InvalidInput(format!("variabel {} belum diatur", a.key_env)))?;
    let provider = GeminiProvider::new(key, &a.model);
    let started = std::time::Instant::now();
    let info = provider.test_connection().await.map_err(|e| match e {
        AiError::Auth => {
            TattaError::Ai("API key ditolak (tidak valid atau tidak punya akses)".into())
        }
        other => TattaError::from(other),
    })?;
    println!(
        "koneksi OK: model {} menjawab dalam {:.1} dtk",
        info.model,
        started.elapsed().as_secs_f32()
    );
    if a.list_models {
        for m in provider.list_models().await? {
            println!("  {}  ({})", m.id, m.display_name);
        }
    }
    Ok(())
}

async fn clip(a: ClipArgs) -> Result<(), TattaError> {
    let key = std::env::var(&a.key_env)
        .ok()
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| TattaError::InvalidInput(format!("variabel {} belum diatur", a.key_env)))?;
    if a.min == 0 || a.min >= a.max {
        return Err(TattaError::InvalidInput(
            "--min harus > 0 dan < --max".into(),
        ));
    }

    let curator = GeminiProvider::new(key, &a.model);
    let sink = StderrSink;
    let store = SqliteStore::open(&a.out.join("job.db"))?;
    let ctx = JobContext {
        job_id: "cli".into(),
        sink: &sink,
        store: Some(&store),
    };
    // Input URL YouTube: unduh dulu ke <out>/source/source.mp4 (dipakai ulang bila --resume).
    let input_str = a.input.to_string_lossy().into_owned();
    let input = if youtube::is_url(&input_str) {
        let ytdlp = YtDlp::new(
            std::env::var("TATTA_YTDLP_BIN").unwrap_or_else(|_| DEFAULT_YTDLP_BIN.to_owned()),
        );
        let dir = a.out.join("source");
        let fetched =
            youtube::fetch_source(&ytdlp, &"cli".into(), &input_str, &dir, a.resume, &sink).await?;
        let meta = &fetched.meta;
        eprintln!(
            "video: {} ({}){}",
            meta.title,
            meta.duration_secs
                .map_or("durasi tidak diketahui".into(), |d| format!("{d:.0} dtk")),
            meta.uploader
                .as_deref()
                .map_or(String::new(), |u| format!(" - {u}"))
        );
        fetched.path
    } else {
        a.input.clone()
    };
    let video_encoder = if a.no_render {
        VideoEncoder::Software
    } else {
        a.encoder.resolve().await
    };
    let opts = ClipJobOptions {
        input,
        out_dir: a.out,
        clip_count: a.clips,
        min_clip_secs: a.min,
        max_clip_secs: a.max,
        language: a.language,
        extra_instructions: a.instructions,
        proxy: ProxyProfile {
            height: a.proxy_height,
            fps: a.proxy_fps,
            ..ProxyProfile::default()
        },
        snap: !a.no_snap,
        subtitles: !a.no_subtitles,
        subtitle_style: SubtitlePreset::from(a.subtitle_style).style(),
        reframe: (!a.no_reframe).then(|| ReframeConfig {
            mode: a.reframe.into(),
            ..ReframeConfig::default()
        }),
        render: !a.no_render,
        resume: a.resume,
        curator_id: a.model.clone(),
        transcriber_id: a
            .whisper_model
            .as_ref()
            .and_then(|m| m.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        encoder: video_encoder,
    };
    let mut detector: Option<Box<dyn FaceDetector>> = match (&a.face_model, a.no_reframe) {
        (Some(m), false) => Some(make_detector(m)?),
        (None, false) if !matches!(a.reframe, ReframeArg::Blur) => {
            eprintln!("catatan: --face-model tidak diatur; reframe memakai blur-fit");
            None
        }
        _ => None,
    };
    let whisper = a.whisper_model.map(|m| {
        let mut w = WhisperCpp::new(a.whisper_bin, m);
        w.threads = a.whisper_threads;
        w
    });
    if whisper.is_none() {
        eprintln!("catatan: --whisper-model tidak diatur; transkripsi dan subtitle dilewati");
    }

    let result = tokio::select! {
        r = run_clip_job(
            &ctx,
            &opts,
            &curator,
            whisper.as_ref().map(|w| w as &dyn TranscriptionProvider),
            detector.as_mut().map(|d| &mut **d as &mut dyn FaceDetector),
        ) => r?,
        _ = tokio::signal::ctrl_c() => return Err(TattaError::Cancelled),
    };

    if !result.transcript.segments.is_empty() {
        println!(
            "\ntranskrip: {} segmen (bahasa: {})",
            result.transcript.segments.len(),
            result.transcript.language.as_deref().unwrap_or("?")
        );
    }
    println!("\nKandidat ({}):", result.candidates.len());
    for c in &result.candidates {
        println!(
            "  {} [{:>6.1}s – {:>6.1}s] skor {:.2}  {}\n      {}",
            c.id,
            c.start_ms as f64 / 1000.0,
            c.end_ms as f64 / 1000.0,
            c.score,
            c.title,
            c.reason
        );
    }
    for o in &result.outputs {
        println!("klip: {}", o.display());
    }
    println!("detail: {}", opts.out_dir.join("candidates.json").display());
    Ok(())
}

fn doctor() -> ExitCode {
    let mut ok = true;
    for (names, required) in [(&REQUIRED_TOOLS[..], true), (&OPTIONAL_TOOLS[..], false)] {
        for name in names {
            // whisper-cli bisa ditunjuk lewat TATTA_WHISPER_BIN (sama seperti `clip`).
            let bin = match *name {
                "whisper-cli" => {
                    std::env::var("TATTA_WHISPER_BIN").unwrap_or_else(|_| name.to_string())
                }
                "yt-dlp" => std::env::var("TATTA_YTDLP_BIN").unwrap_or_else(|_| name.to_string()),
                _ => name.to_string(),
            };
            let status = probe_tool_at(name, &bin);
            match status.version {
                Some(v) => println!("ok       {name}: {v}"),
                None if required => {
                    ok = false;
                    println!("MISSING  {name} (wajib)");
                }
                None => println!("missing  {name} (opsional)"),
            }
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
