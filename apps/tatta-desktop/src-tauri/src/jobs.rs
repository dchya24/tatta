//! Job klip di desktop: validasi request, event progres untuk `tauri::ipc::Channel`, pengelola
//! job aktif (satu per waktu, bisa dibatalkan), dan perakitan pipeline `tatta-core`.
//!
//! Logika di sini murni Rust (tanpa webview) agar bisa diuji; `commands.rs` hanya membungkusnya.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tatta_ai::GeminiProvider;
use tatta_core::ingest::youtube::{self, YtDlp, validate_youtube_url};
use tatta_core::media::encoder::VideoEncoder;
use tatta_core::pipeline::{ClipJobOptions, ClipJobResult, JobContext, run_clip_job};
use tatta_core::reframe::analyze::ReframeConfig;
use tatta_core::store::SqliteStore;
use tatta_core::transcribe::whisper::WhisperCpp;
use tatta_types::{
    ClipCandidate, JobProgressEvent, JobStage, ProgressSink, ProxyProfile, SubtitlePreset,
    TattaError, TattaResult,
};

const VIDEO_EXTENSIONS: [&str; 4] = ["mp4", "mov", "mkv", "webm"];

// ---------- request dari UI ----------

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SourceDto {
    File { path: String },
    Url { url: String },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartJobRequest {
    pub source: SourceDto,
    pub clip_count: u32,
    pub min_clip_secs: u32,
    pub max_clip_secs: u32,
    pub language: Option<String>,
    pub instructions: Option<String>,
    pub subtitle_style: SubtitlePreset,
    /// Lanjutkan proyek ini (id dari `StartedJob`); `None` = proyek baru.
    pub resume_project: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum JobInput {
    File(PathBuf),
    Url(String),
}

/// Request yang sudah divalidasi dan siap dijalankan.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidatedJob {
    pub project_id: String,
    pub project_dir: PathBuf,
    pub resume: bool,
    pub input: JobInput,
    pub clip_count: u32,
    pub min_clip_secs: u32,
    pub max_clip_secs: u32,
    pub language: Option<String>,
    pub instructions: Option<String>,
    pub subtitle_preset: SubtitlePreset,
}

fn invalid(msg: impl Into<String>) -> TattaError {
    TattaError::InvalidInput(msg.into())
}

fn normalize_language(raw: Option<&str>) -> TattaResult<Option<String>> {
    let Some(l) = raw.map(str::trim).filter(|l| !l.is_empty() && *l != "auto") else {
        return Ok(None);
    };
    if (2..=3).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphabetic()) {
        Ok(Some(l.to_ascii_lowercase()))
    } else {
        Err(invalid(
            "kode bahasa harus 2–3 huruf (mis. id, en) atau auto",
        ))
    }
}

/// Memvalidasi request dari UI. `now_ms` dipakai untuk id proyek baru (disuntikkan agar teruji).
pub fn validate_request(
    req: &StartJobRequest,
    projects_dir: &Path,
    now_ms: u128,
) -> TattaResult<ValidatedJob> {
    if !(1..=10).contains(&req.clip_count) {
        return Err(invalid("jumlah klip harus 1–10"));
    }
    if req.min_clip_secs == 0 || req.min_clip_secs >= req.max_clip_secs || req.max_clip_secs > 600 {
        return Err(invalid("durasi klip: 1 ≤ min < maks ≤ 600 detik"));
    }
    let instructions = req
        .instructions
        .as_deref()
        .map(str::trim)
        .filter(|i| !i.is_empty());
    if instructions.is_some_and(|i| i.chars().count() > 1000) {
        return Err(invalid("instruksi maksimal 1000 karakter"));
    }
    let language = normalize_language(req.language.as_deref())?;

    let input = match &req.source {
        SourceDto::Url { url } => JobInput::Url(validate_youtube_url(url)?),
        SourceDto::File { path } => {
            let p = PathBuf::from(path);
            let ext_ok = p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| VIDEO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()));
            if !ext_ok {
                return Err(invalid("format harus mp4, mov, mkv, atau webm"));
            }
            if !p.is_file() {
                return Err(invalid(format!("file tidak ditemukan: {path}")));
            }
            JobInput::File(p)
        }
    };

    let (project_id, resume) = match req.resume_project.as_deref() {
        Some(id) if !crate::review::is_valid_project_id(id) => {
            return Err(invalid("id proyek tidak valid"));
        }
        Some(id) => {
            if !projects_dir.join(id).is_dir() {
                return Err(invalid("proyek yang akan dilanjutkan tidak ditemukan"));
            }
            (id.to_owned(), true)
        }
        None => (format!("proj-{now_ms}"), false),
    };
    Ok(ValidatedJob {
        project_dir: projects_dir.join(&project_id),
        project_id,
        resume,
        input,
        clip_count: req.clip_count,
        min_clip_secs: req.min_clip_secs,
        max_clip_secs: req.max_clip_secs,
        language,
        instructions: instructions.map(str::to_owned),
        subtitle_preset: req.subtitle_style,
    })
}

pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

// ---------- event ke UI ----------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CandidateDto {
    pub id: String,
    pub title: String,
    pub reason: String,
    pub score: f32,
    pub start_ms: u64,
    pub end_ms: u64,
}

impl From<&ClipCandidate> for CandidateDto {
    fn from(c: &ClipCandidate) -> Self {
        Self {
            id: c.id.clone(),
            title: c.title.clone(),
            reason: c.reason.clone(),
            score: c.score,
            start_ms: c.start_ms,
            end_ms: c.end_ms,
        }
    }
}

/// Event pada `Channel`. Diskriminator `type`; field camelCase.
#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum JobEvent {
    Progress {
        job_id: String,
        stage: JobStage,
        percent: f32,
        message: String,
        clip_id: Option<String>,
    },
    Finished {
        project_id: String,
        outputs: Vec<String>,
        candidates: Vec<CandidateDto>,
    },
    Failed {
        error: TattaError,
    },
    Cancelled,
}

impl From<JobProgressEvent> for JobEvent {
    fn from(e: JobProgressEvent) -> Self {
        Self::Progress {
            job_id: e.job_id,
            stage: e.stage,
            percent: e.percent,
            message: e.message,
            clip_id: e.clip_id,
        }
    }
}

pub fn finished_event(project_id: &str, r: &ClipJobResult) -> JobEvent {
    JobEvent::Finished {
        project_id: project_id.to_owned(),
        outputs: r
            .outputs
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
        candidates: r.candidates.iter().map(CandidateDto::from).collect(),
    }
}

/// Mengirim event ke UI; implementasi nyata membungkus `tauri::ipc::Channel`.
pub trait EventSender: Send + Sync {
    fn send(&self, event: JobEvent);
}

impl EventSender for tauri::ipc::Channel<JobEvent> {
    fn send(&self, event: JobEvent) {
        // Jendela yang sudah ditutup bukan alasan menggagalkan job.
        let _ = tauri::ipc::Channel::send(self, event);
    }
}

/// Adaptor `ProgressSink` (core) → event UI.
pub struct SinkAdapter(pub Arc<dyn EventSender>);

impl ProgressSink for SinkAdapter {
    fn emit(&self, event: JobProgressEvent) {
        self.0.send(event.into());
    }
}

// ---------- pengelola job aktif ----------

struct Active {
    id: String,
    handle: tauri::async_runtime::JoinHandle<()>,
    on_cancel: Box<dyn FnOnce() + Send>,
}

/// Satu job aktif pada satu waktu (CPU/GPU dan disk dipakai penuh oleh pipeline).
#[derive(Clone, Default)]
pub struct JobManager {
    inner: Arc<Mutex<Option<Active>>>,
}

impl JobManager {
    fn lock(&self) -> TattaResult<std::sync::MutexGuard<'_, Option<Active>>> {
        self.inner
            .lock()
            .map_err(|_| TattaError::Io("status job rusak".into()))
    }

    pub fn is_running(&self) -> bool {
        self.lock().map(|g| g.is_some()).unwrap_or(false)
    }

    /// Menjalankan `fut` sebagai job `id`. Ditolak bila sudah ada job aktif.
    /// `on_cancel` dipanggil sekali bila job dibatalkan lewat `cancel`.
    pub fn start<F>(
        &self,
        id: &str,
        fut: F,
        on_cancel: impl FnOnce() + Send + 'static,
    ) -> TattaResult<()>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let mut guard = self.lock()?;
        if guard.is_some() {
            return Err(invalid("sudah ada job yang sedang berjalan"));
        }
        let inner = self.inner.clone();
        let owned = id.to_owned();
        let handle = tauri::async_runtime::spawn(async move {
            fut.await;
            // Selesai normal: lepaskan slot (hanya bila masih milik job ini).
            if let Ok(mut g) = inner.lock()
                && g.as_ref().is_some_and(|a| a.id == owned)
            {
                *g = None;
            }
        });
        *guard = Some(Active {
            id: id.to_owned(),
            handle,
            on_cancel: Box::new(on_cancel),
        });
        Ok(())
    }

    /// Membatalkan job `id`: future dihentikan (subprocess ffmpeg/whisper/yt-dlp ikut mati lewat
    /// `kill_on_drop`). `false` bila tidak ada job aktif dengan id itu.
    pub fn cancel(&self, id: &str) -> bool {
        let active = match self.lock() {
            Ok(mut g) if g.as_ref().is_some_and(|a| a.id == id) => g.take(),
            _ => None,
        };
        match active {
            Some(a) => {
                a.handle.abort();
                (a.on_cancel)();
                true
            }
            None => false,
        }
    }
}

// ---------- perakitan pipeline ----------

/// Lokasi alat eksternal: variabel lingkungan (eksplisit, menang), lalu `tools/` dan `models/`
/// hasil `scripts/setup-models.sh` di checkout pengembangan, lalu sidecar hasil bundling (di
/// sebelah executable; model di folder resource aplikasi), lalu nama biner di PATH.
#[derive(Debug, Clone)]
pub struct ToolPaths {
    pub ytdlp_bin: String,
    /// `TATTA_YTDLP_BIN` diatur: pilihan eksplisit, tidak digantikan salinan hasil pembaruan.
    pub ytdlp_pinned: bool,
    pub whisper_bin: String,
    pub whisper_model: Option<PathBuf>,
}

/// Model whisper yang diutamakan saat menemukan beberapa (sama dengan default setup-models.sh).
const PREFERRED_WHISPER_MODEL: &str = "ggml-large-v3-turbo-q5_0.bin";

/// Folder kerja dan lokasi executable beserta induknya: kandidat akar checkout pengembangan
/// (mis. `src-tauri` → `apps/tatta-desktop` → `apps` → akar repo).
pub fn dev_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let starts = [
        std::env::current_dir().ok(),
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf)),
    ];
    for start in starts.into_iter().flatten() {
        for dir in start.ancestors().take(7) {
            let dir = dir.to_path_buf();
            if !roots.contains(&dir) {
                roots.push(dir);
            }
        }
    }
    roots
}

/// File pertama yang ada di salah satu `roots/<rel>` (urut `roots`, lalu urut `rels`).
fn find_in_roots(roots: &[PathBuf], rels: &[&[&str]]) -> Option<PathBuf> {
    roots.iter().find_map(|root| {
        rels.iter()
            .map(|rel| rel.iter().fold(root.clone(), |p, part| p.join(part)))
            .find(|p| p.is_file())
    })
}

fn find_whisper_model(roots: &[PathBuf]) -> Option<PathBuf> {
    roots.iter().find_map(|root| {
        let dir = root.join("models");
        let preferred = dir.join(PREFERRED_WHISPER_MODEL);
        if preferred.is_file() {
            return Some(preferred);
        }
        let mut found: Vec<PathBuf> = std::fs::read_dir(&dir)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension().is_some_and(|e| e == "bin")
                    && p.file_name()
                        .is_some_and(|n| n.to_string_lossy().starts_with("ggml-"))
            })
            .collect();
        found.sort();
        found.into_iter().next()
    })
}

impl ToolPaths {
    /// Salinan dengan `ytdlp_bin` diganti yt-dlp hasil pembaruan pengguna di `updated_dir` bila
    /// ada (kecuali `TATTA_YTDLP_BIN` mengunci pilihan). Dipanggil per job, jadi pembaruan
    /// langsung berlaku tanpa memulai ulang aplikasi.
    pub fn with_updated_ytdlp(&self, updated_dir: &Path) -> Self {
        let mut t = self.clone();
        if !self.ytdlp_pinned {
            let p = updated_dir.join(tatta_core::ingest::ytdlp_update::installed_name(
                std::env::consts::OS,
            ));
            if p.is_file() {
                t.ytdlp_bin = p.to_string_lossy().into_owned();
            }
        }
        t
    }

    /// Dari variabel lingkungan dan pencarian di `extra_roots` (mis. folder resource aplikasi hasil bundling)
    /// dicari lebih dulu.
    pub fn from_env_with(extra_roots: &[PathBuf]) -> Self {
        let mut roots = extra_roots.to_vec();
        for r in dev_roots() {
            if !roots.contains(&r) {
                roots.push(r);
            }
        }
        Self::resolve(|k| std::env::var(k).ok(), &roots)
    }

    /// `get` mengembalikan nilai variabel; nilai kosong dianggap tidak ada. Variabel yang
    /// diatur menang atas pencarian di `roots`. Model whisper yang diatur tetapi filenya tidak
    /// ada dianggap belum dikonfigurasi (transkripsi dimatikan).
    pub fn resolve(get: impl Fn(&str) -> Option<String>, roots: &[PathBuf]) -> Self {
        let var = |k: &str| get(k).filter(|v| !v.trim().is_empty());
        let as_string = |p: PathBuf| p.to_string_lossy().into_owned();
        Self {
            ytdlp_pinned: var("TATTA_YTDLP_BIN").is_some(),
            ytdlp_bin: var("TATTA_YTDLP_BIN")
                .or_else(|| {
                    find_in_roots(
                        roots,
                        &[
                            &["tools", "yt-dlp-venv", "bin", "yt-dlp"],
                            &["tools", "yt-dlp-venv", "Scripts", "yt-dlp.exe"],
                            // Sidecar hasil bundling: tanpa akhiran target-triple.
                            &["yt-dlp"],
                            &["yt-dlp.exe"],
                        ],
                    )
                    .map(as_string)
                })
                .unwrap_or_else(|| youtube::DEFAULT_YTDLP_BIN.into()),
            whisper_bin: var("TATTA_WHISPER_BIN")
                .or_else(|| {
                    find_in_roots(
                        roots,
                        &[
                            &["tools", "whisper.cpp", "build", "bin", "whisper-cli"],
                            &[
                                "tools",
                                "whisper.cpp",
                                "build",
                                "bin",
                                "Release",
                                "whisper-cli.exe",
                            ],
                            &["tools", "whisper.cpp", "build", "bin", "whisper-cli.exe"],
                            &["whisper-cli"],
                            &["whisper-cli.exe"],
                        ],
                    )
                    .map(as_string)
                })
                .unwrap_or_else(|| "whisper-cli".into()),
            whisper_model: match var("TATTA_WHISPER_MODEL") {
                Some(m) => Some(PathBuf::from(m)).filter(|p| p.is_file()),
                None => find_whisper_model(roots),
            },
        }
    }
}

pub struct JobRun {
    pub job: ValidatedJob,
    pub model: String,
    pub curator: GeminiProvider,
    pub tools: ToolPaths,
    pub encoder: VideoEncoder,
}

/// Menjalankan job sampai selesai: unduh sumber (bila URL), lalu pipeline dengan checkpoint
/// SQLite di folder proyek (resume).
pub async fn run_job(run: JobRun, sink: &SinkAdapter) -> TattaResult<ClipJobResult> {
    let JobRun {
        job,
        model,
        curator,
        tools,
        encoder,
    } = run;
    std::fs::create_dir_all(&job.project_dir)?;
    let ctx_id = job.project_id.clone();

    let (input, title) = match &job.input {
        JobInput::File(p) => (
            p.clone(),
            p.file_stem()
                .map_or_else(|| "Video".into(), |n| n.to_string_lossy().into_owned()),
        ),
        JobInput::Url(url) => {
            let ytdlp = YtDlp::new(&tools.ytdlp_bin);
            let fetched = youtube::fetch_source(
                &ytdlp,
                &ctx_id,
                url,
                &job.project_dir.join("source"),
                job.resume,
                sink,
            )
            .await?;
            (fetched.path, fetched.meta.title)
        }
    };

    let whisper = tools.whisper_model.as_ref().map(|m| {
        let mut w = WhisperCpp::new(&tools.whisper_bin, m);
        w.threads = std::thread::available_parallelism()
            .ok()
            .map(|n| n.get().min(u32::MAX as usize) as u32);
        w
    });
    // Dibutuhkan halaman review (render ulang klip) setelah job selesai.
    let probed = tatta_core::ingest::local::probe(&input).await?;
    crate::review::write_project_meta(
        &job.project_dir,
        &crate::review::ProjectMeta {
            source_path: input.clone(),
            title,
            source_duration_ms: probed.duration_ms,
            subtitle_preset: job.subtitle_preset,
            has_transcript: whisper.is_some(),
            created_ms: now_ms(),
        },
    )?;
    let store = SqliteStore::open(&job.project_dir.join("job.db"))?;
    let ctx = JobContext {
        job_id: ctx_id,
        sink,
        store: Some(&store),
    };
    let opts = ClipJobOptions {
        input,
        out_dir: job.project_dir.clone(),
        clip_count: job.clip_count,
        min_clip_secs: job.min_clip_secs,
        max_clip_secs: job.max_clip_secs,
        language: job.language,
        extra_instructions: job.instructions,
        proxy: ProxyProfile::default(),
        snap: true,
        subtitles: whisper.is_some(),
        subtitle_style: job.subtitle_preset.style(),
        reframe: Some(ReframeConfig::default()),
        render: true,
        resume: job.resume,
        curator_id: model,
        transcriber_id: tools
            .whisper_model
            .as_ref()
            .and_then(|m| m.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        encoder,
    };
    run_clip_job(
        &ctx,
        &opts,
        &curator,
        whisper
            .as_ref()
            .map(|w| w as &dyn tatta_ai::TranscriptionProvider),
        None,
    )
    .await
}

/// Event akhir dari hasil `run_job`.
pub fn outcome_event(project_id: &str, res: TattaResult<ClipJobResult>) -> JobEvent {
    match res {
        Ok(r) => finished_event(project_id, &r),
        Err(TattaError::Cancelled) => JobEvent::Cancelled,
        Err(error) => JobEvent::Failed { error },
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::Duration;

    use tatta_core::store::JobStore;

    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tatta-jobs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn req(source: SourceDto) -> StartJobRequest {
        StartJobRequest {
            source,
            clip_count: 3,
            min_clip_secs: 20,
            max_clip_secs: 90,
            language: None,
            instructions: None,
            subtitle_style: SubtitlePreset::Classic,
            resume_project: None,
        }
    }

    fn file_req(dir: &Path, name: &str) -> StartJobRequest {
        let p = dir.join(name);
        std::fs::write(&p, b"x").unwrap();
        req(SourceDto::File {
            path: p.to_string_lossy().into_owned(),
        })
    }

    #[test]
    fn accepts_valid_file_and_url_requests() {
        let d = tmp("valid");
        let v = validate_request(&file_req(&d, "a.MP4"), &d, 1234).unwrap();
        assert_eq!(v.project_id, "proj-1234");
        assert!(!v.resume);
        assert!(matches!(v.input, JobInput::File(_)));
        let u = validate_request(
            &req(SourceDto::Url {
                url: "https://youtu.be/abc".into(),
            }),
            &d,
            1,
        )
        .unwrap();
        assert!(matches!(u.input, JobInput::Url(_)));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn rejects_bad_sources() {
        let d = tmp("badsrc");
        assert!(validate_request(&file_req(&d, "a.txt"), &d, 1).is_err());
        let missing = req(SourceDto::File {
            path: d.join("nope.mp4").to_string_lossy().into_owned(),
        });
        assert!(validate_request(&missing, &d, 1).is_err());
        for url in [
            "https://evil.com/watch?v=a",
            "--exec=x",
            "http://youtu.be/a",
            "",
        ] {
            let r = req(SourceDto::Url { url: url.into() });
            assert!(validate_request(&r, &d, 1).is_err(), "{url}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn rejects_bad_parameters() {
        let d = tmp("params");
        let base = file_req(&d, "a.mp4");
        let bad = |f: &dyn Fn(&mut StartJobRequest)| {
            let mut r = base.clone();
            f(&mut r);
            assert!(validate_request(&r, &d, 1).is_err());
        };
        bad(&|r| r.clip_count = 0);
        bad(&|r| r.clip_count = 11);
        bad(&|r| r.min_clip_secs = 0);
        bad(&|r| r.min_clip_secs = 90);
        bad(&|r| r.max_clip_secs = 601);
        bad(&|r| r.language = Some("indonesia".into()));
        bad(&|r| r.language = Some("i1".into()));
        bad(&|r| r.instructions = Some("x".repeat(1001)));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn normalizes_language_and_instructions() {
        let d = tmp("norm");
        let mut r = file_req(&d, "a.mp4");
        r.language = Some(" ID ".into());
        r.instructions = Some("  fokus lucu  ".into());
        let v = validate_request(&r, &d, 1).unwrap();
        assert_eq!(v.language.as_deref(), Some("id"));
        assert_eq!(v.instructions.as_deref(), Some("fokus lucu"));
        r.language = Some("auto".into());
        r.instructions = Some("   ".into());
        let v = validate_request(&r, &d, 1).unwrap();
        assert_eq!((v.language, v.instructions), (None, None));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn resume_requires_existing_valid_project_id() {
        let d = tmp("resume");
        std::fs::create_dir_all(d.join("proj-42")).unwrap();
        let mut r = file_req(&d, "a.mp4");
        r.resume_project = Some("proj-42".into());
        let v = validate_request(&r, &d, 1).unwrap();
        assert!(v.resume);
        assert_eq!(v.project_id, "proj-42");
        assert_eq!(v.project_dir, d.join("proj-42"));
        for bad in ["../etc", "proj-", "proj-1/../x", "x", "proj-99"] {
            r.resume_project = Some(bad.into());
            assert!(validate_request(&r, &d, 1).is_err(), "{bad}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn events_serialize_to_the_ui_contract() {
        let p = JobEvent::Progress {
            job_id: "proj-1".into(),
            stage: JobStage::Transcribe,
            percent: 42.5,
            message: "transkripsi".into(),
            clip_id: None,
        };
        assert_eq!(
            serde_json::to_value(&p).unwrap(),
            serde_json::json!({"type":"progress","jobId":"proj-1","stage":"transcribe",
                "percent":42.5,"message":"transkripsi","clipId":null})
        );
        let f = JobEvent::Failed {
            error: TattaError::Ai("503".into()),
        };
        assert_eq!(
            serde_json::to_value(&f).unwrap(),
            serde_json::json!({"type":"failed","error":{"kind":"ai","message":"503"}})
        );
        assert_eq!(
            serde_json::to_value(JobEvent::Cancelled).unwrap(),
            serde_json::json!({"type":"cancelled"})
        );
        let done = JobEvent::Finished {
            project_id: "proj-1".into(),
            outputs: vec!["/x/01.mp4".into()],
            candidates: vec![CandidateDto {
                id: "clip-01".into(),
                title: "T".into(),
                reason: "R".into(),
                score: 0.9,
                start_ms: 1000,
                end_ms: 2000,
            }],
        };
        let v = serde_json::to_value(&done).unwrap();
        assert_eq!(v["type"], "finished");
        assert_eq!(v["candidates"][0]["startMs"], 1000);
        assert_eq!(v["projectId"], "proj-1");
    }

    #[test]
    fn request_deserializes_from_the_ui_contract() {
        let json = r#"{"source":{"kind":"url","url":"https://youtu.be/a"},"clipCount":3,
            "minClipSecs":20,"maxClipSecs":90,"language":null,"instructions":null,
            "subtitleStyle":"boxed","resumeProject":null}"#;
        let r: StartJobRequest = serde_json::from_str(json).unwrap();
        assert!(matches!(r.source, SourceDto::Url { .. }));
        assert_eq!(r.subtitle_style, SubtitlePreset::Boxed);
        let file = r#"{"kind":"file","path":"/a/b.mp4"}"#;
        assert!(matches!(
            serde_json::from_str::<SourceDto>(file).unwrap(),
            SourceDto::File { .. }
        ));
    }

    async fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
        for _ in 0..100 {
            if cond() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    #[tokio::test]
    async fn manager_allows_one_job_and_frees_slot_when_done() {
        let m = JobManager::default();
        let (tx, rx) = tokio::sync::oneshot::channel::<()>();
        m.start(
            "a",
            async move {
                let _ = rx.await;
            },
            || {},
        )
        .unwrap();
        assert!(m.is_running());
        assert!(
            m.start("b", async {}, || {}).is_err(),
            "job kedua harus ditolak"
        );
        tx.send(()).unwrap();
        assert!(wait_until(|| !m.is_running()).await, "slot tidak dilepas");
        m.start("c", async {}, || {}).unwrap();
        assert!(wait_until(|| !m.is_running()).await);
    }

    struct DropFlag(Arc<AtomicBool>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn cancel_drops_the_future_and_runs_hook_once() {
        let m = JobManager::default();
        let dropped = Arc::new(AtomicBool::new(false));
        let hooks = Arc::new(AtomicUsize::new(0));
        let flag = DropFlag(dropped.clone());
        let h = hooks.clone();
        m.start(
            "job-1",
            async move {
                let _keep = flag;
                std::future::pending::<()>().await;
            },
            move || {
                h.fetch_add(1, Ordering::SeqCst);
            },
        )
        .unwrap();
        assert!(!m.cancel("lain"), "id lain tidak boleh membatalkan");
        assert!(m.is_running());
        assert!(m.cancel("job-1"));
        assert!(!m.cancel("job-1"), "pembatalan kedua tidak berefek");
        assert!(
            wait_until(|| dropped.load(Ordering::SeqCst)).await,
            "future tidak di-drop"
        );
        assert_eq!(hooks.load(Ordering::SeqCst), 1);
        assert!(!m.is_running());
        m.start("job-2", async {}, || {}).unwrap();
    }

    #[test]
    fn tool_paths_come_from_lookup_with_defaults() {
        let d = tmp("tools");
        let model = d.join("m.bin");
        std::fs::write(&model, b"x").unwrap();
        let env = |pairs: Vec<(&'static str, String)>| {
            move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone())
        };

        let none = ToolPaths::resolve(env(vec![]), &[]);
        assert_eq!(none.ytdlp_bin, "yt-dlp");
        assert_eq!(none.whisper_bin, "whisper-cli");
        assert!(none.whisper_model.is_none());

        let set = ToolPaths::resolve(
            env(vec![
                ("TATTA_YTDLP_BIN", "/opt/yt-dlp".into()),
                ("TATTA_WHISPER_BIN", "/opt/whisper".into()),
                ("TATTA_WHISPER_MODEL", model.to_string_lossy().into_owned()),
            ]),
            &[],
        );
        assert_eq!(set.ytdlp_bin, "/opt/yt-dlp");
        assert_eq!(set.whisper_model.as_deref(), Some(model.as_path()));

        // Model yang filenya tidak ada, dan nilai kosong, dianggap belum diatur.
        let missing = ToolPaths::resolve(
            env(vec![
                ("TATTA_WHISPER_MODEL", "/tidak/ada.bin".into()),
                ("TATTA_YTDLP_BIN", "  ".into()),
            ]),
            &[],
        );
        assert!(missing.whisper_model.is_none());
        assert_eq!(missing.ytdlp_bin, "yt-dlp");
        let _ = std::fs::remove_dir_all(d);
    }

    struct Collector(Mutex<Vec<JobEvent>>);
    impl EventSender for Collector {
        fn send(&self, event: JobEvent) {
            self.0.lock().unwrap().push(event);
        }
    }

    fn real_request(path: &str) -> StartJobRequest {
        StartJobRequest {
            source: SourceDto::File { path: path.into() },
            clip_count: 2,
            min_clip_secs: 10,
            max_clip_secs: 30,
            language: Some("en".into()),
            instructions: None,
            subtitle_style: SubtitlePreset::Classic,
            resume_project: None,
        }
    }

    /// Manual: pipeline sungguhan lewat `run_job` (butuh ffmpeg, GEMINI_API_KEY, dan video uji).
    /// `source scripts/dev-env.sh; TATTA_TEST_VIDEO=/path/video.mp4 cargo test real_run_job -- --ignored --nocapture`
    #[tokio::test]
    #[ignore = "memanggil Gemini dan whisper sungguhan; jalankan manual"]
    async fn real_run_job_then_resume_skips_everything() {
        let key = std::env::var("GEMINI_API_KEY").expect("GEMINI_API_KEY");
        let video = std::env::var("TATTA_TEST_VIDEO").expect("TATTA_TEST_VIDEO");
        let model = tatta_ai::normalize_model_id(
            &std::env::var("TATTA_GEMINI_MODEL").unwrap_or_else(|_| tatta_ai::DEFAULT_MODEL.into()),
        );
        let dir = tmp("real");
        let mut request = real_request(&video);
        let events = Arc::new(Collector(Mutex::new(Vec::new())));

        let mut results = Vec::new();
        for round in 0..2 {
            events.0.lock().unwrap().clear();
            let job = validate_request(&request, &dir, 1_000).unwrap();
            let started = std::time::Instant::now();
            let res = run_job(
                JobRun {
                    job,
                    model: model.clone(),
                    curator: GeminiProvider::new(key.clone(), &model),
                    tools: ToolPaths::from_env_with(&[]),
                    encoder: VideoEncoder::Software,
                },
                &SinkAdapter(events.clone()),
            )
            .await
            .expect("job gagal");
            let evs = events.0.lock().unwrap().clone();
            let stored = evs
                .iter()
                .filter(|e| {
                    matches!(e, JobEvent::Progress { message, .. }
                        if message.contains("tersimpan") || message.contains("sudah dirender"))
                })
                .count();
            let took = started.elapsed();
            println!(
                "ronde {round}: {took:?}, {} event, {stored} dari checkpoint, {} klip",
                evs.len(),
                res.outputs.len()
            );
            results.push((res, stored, took));
            request.resume_project = Some("proj-1000".into());
        }
        let (first, _, _) = &results[0];
        assert!(!first.outputs.is_empty() && first.outputs.iter().all(|p| p.is_file()));
        let (second, stored, took) = &results[1];
        assert_eq!(second.outputs, first.outputs);
        assert!(*stored >= 3, "resume harus memakai checkpoint");
        assert!(took.as_secs() < 30, "resume terlalu lama: {took:?}");
        let record = SqliteStore::open(&dir.join("proj-1000").join("job.db"))
            .unwrap()
            .job("proj-1000")
            .unwrap()
            .unwrap();
        assert_eq!(record.status, tatta_types::JobStatus::Succeeded);

        // Review pada keluaran nyata: project.json ditulis run_job, transkrip asli, render ulang.
        let review = crate::review::Project::open(&dir, "proj-1000").expect("project.json hilang");
        let view = review.view().unwrap();
        assert!(view.has_transcript, "whisper harus aktif untuk uji ini");
        let clip = view.clips.first().expect("tidak ada klip");
        assert!(clip.output_path.is_some());
        assert!(!clip.lines.is_empty(), "baris subtitle kosong");
        let original_len = clip.end_ms - clip.start_ms;
        let first = clip.lines.first().unwrap().clone();
        let sink = SinkAdapter(events.clone());
        let updated = review
            .rerender(
                &clip.id,
                &crate::review::RerenderRequest {
                    start_ms: clip.start_ms,
                    end_ms: clip.end_ms - 2_000,
                    lines: vec![crate::review::LineEdit {
                        index: 0,
                        text: format!("{} (disunting)", first.text),
                    }],
                },
                &sink,
                VideoEncoder::Software,
            )
            .await
            .expect("render ulang gagal");
        assert_eq!(updated.end_ms - updated.start_ms, original_len - 2_000);
        assert!(updated.edited);
        let out = std::path::PathBuf::from(updated.output_path.unwrap());
        let probed = tatta_core::ingest::local::probe(&out).await.unwrap();
        println!(
            "review: {} -> {} ms (probe {} ms), baris 0: {:?}",
            original_len,
            updated.end_ms - updated.start_ms,
            probed.duration_ms,
            updated.lines.first().map(|l| l.text.clone())
        );
        assert!(probed.duration_ms.abs_diff(original_len - 2_000) < 500);
        assert!(updated.lines.iter().any(|l| l.text.contains("(disunting)")));
    }

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn updated_ytdlp_wins_over_bundled_unless_pinned_by_env() {
        let app = tmp("upd-app");
        touch(&app.join("yt-dlp"));
        let bin = tmp("upd-bin");
        let base = ToolPaths::resolve(|_| None, std::slice::from_ref(&app));
        assert!(!base.ytdlp_pinned);

        // Belum ada salinan hasil pembaruan: tetap bawaan.
        assert_eq!(base.with_updated_ytdlp(&bin).ytdlp_bin, base.ytdlp_bin);

        touch(&bin.join(tatta_core::ingest::ytdlp_update::installed_name(
            std::env::consts::OS,
        )));
        let updated = base.with_updated_ytdlp(&bin);
        assert_ne!(updated.ytdlp_bin, base.ytdlp_bin);
        assert!(Path::new(&updated.ytdlp_bin).starts_with(&bin));

        // Variabel lingkungan mengunci pilihan.
        let pinned = ToolPaths::resolve(
            |k| (k == "TATTA_YTDLP_BIN").then(|| "/opt/yt-dlp".to_owned()),
            std::slice::from_ref(&app),
        );
        assert!(pinned.ytdlp_pinned);
        assert_eq!(pinned.with_updated_ytdlp(&bin).ytdlp_bin, "/opt/yt-dlp");
        let _ = std::fs::remove_dir_all(app);
        let _ = std::fs::remove_dir_all(bin);
    }

    #[test]
    fn bundled_sidecars_and_model_are_discovered_and_extra_roots_win() {
        let app = tmp("bundled-app");
        touch(&app.join("whisper-cli"));
        touch(&app.join("yt-dlp"));
        touch(&app.join("models/ggml-tiny.bin"));
        let dev = tmp("bundled-dev");
        touch(&dev.join("tools/whisper.cpp/build/bin/whisper-cli"));

        let only_app = ToolPaths::resolve(|_| None, std::slice::from_ref(&app));
        assert_eq!(
            PathBuf::from(&only_app.whisper_bin),
            app.join("whisper-cli")
        );
        assert_eq!(PathBuf::from(&only_app.ytdlp_bin), app.join("yt-dlp"));
        assert_eq!(
            only_app.whisper_model,
            Some(app.join("models/ggml-tiny.bin"))
        );

        // Root yang lebih dulu (resource aplikasi) menang atas checkout dev.
        let both = ToolPaths::resolve(|_| None, &[app.clone(), dev.clone()]);
        assert_eq!(PathBuf::from(&both.whisper_bin), app.join("whisper-cli"));
        let _ = std::fs::remove_dir_all(app);
        let _ = std::fs::remove_dir_all(dev);
    }

    #[test]
    fn tools_are_discovered_in_a_dev_checkout_without_env() {
        let root = tmp("discover");
        touch(&root.join("tools/yt-dlp-venv/bin/yt-dlp"));
        touch(&root.join("tools/whisper.cpp/build/bin/whisper-cli"));
        touch(&root.join("models/ggml-tiny.bin"));
        touch(&root.join("models/ggml-large-v3-turbo-q5_0.bin"));
        touch(&root.join("models/bukan-model.txt"));

        let t = ToolPaths::resolve(|_| None, std::slice::from_ref(&root));
        assert_eq!(
            PathBuf::from(&t.ytdlp_bin),
            root.join("tools/yt-dlp-venv/bin/yt-dlp")
        );
        assert_eq!(
            PathBuf::from(&t.whisper_bin),
            root.join("tools/whisper.cpp/build/bin/whisper-cli")
        );
        assert_eq!(
            t.whisper_model,
            Some(root.join("models/ggml-large-v3-turbo-q5_0.bin")),
            "model yang diutamakan menang"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn discovery_falls_back_to_any_ggml_model_and_to_path_names() {
        let root = tmp("fallback");
        touch(&root.join("models/ggml-b.bin"));
        touch(&root.join("models/ggml-a.bin"));
        let t = ToolPaths::resolve(|_| None, std::slice::from_ref(&root));
        assert_eq!(
            t.whisper_model,
            Some(root.join("models/ggml-a.bin")),
            "urut nama"
        );
        assert_eq!(t.ytdlp_bin, "yt-dlp", "tanpa temuan: nama di PATH");
        assert_eq!(t.whisper_bin, "whisper-cli");
        let none = ToolPaths::resolve(|_| None, &[tmp("kosong")]);
        assert!(none.whisper_model.is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn explicit_variables_beat_discovery() {
        let root = tmp("precedence");
        touch(&root.join("tools/yt-dlp-venv/bin/yt-dlp"));
        touch(&root.join("models/ggml-large-v3-turbo-q5_0.bin"));
        let env = |k: &str| match k {
            "TATTA_YTDLP_BIN" => Some("/opt/yt-dlp".to_string()),
            // Diatur tetapi filenya tidak ada: dihormati sebagai "tidak ada", bukan diganti temuan.
            "TATTA_WHISPER_MODEL" => Some("/tidak/ada.bin".to_string()),
            _ => None,
        };
        let t = ToolPaths::resolve(env, std::slice::from_ref(&root));
        assert_eq!(t.ytdlp_bin, "/opt/yt-dlp");
        assert!(t.whisper_model.is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn dev_roots_include_ancestors_without_duplicates() {
        let roots = dev_roots();
        assert!(!roots.is_empty());
        let mut sorted = roots.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), roots.len(), "ada akar ganda");
        let cwd = std::env::current_dir().unwrap();
        assert!(roots.contains(&cwd));
    }

    /// Memakai checkout asli (tanpa variabel lingkungan): `pnpm … dev` harus menemukan alat hasil
    /// `scripts/setup-models.sh` sendiri. Dilewati bila alat belum dipasang (mis. di CI).
    #[test]
    fn this_checkouts_tools_are_found_without_any_environment() {
        let t = ToolPaths::resolve(|_| None, &dev_roots());
        let venv_present = dev_roots()
            .iter()
            .any(|r| r.join("tools/yt-dlp-venv/bin/yt-dlp").is_file());
        if !venv_present {
            eprintln!("tools/ tidak ada di checkout ini, tes dilewati");
            return;
        }
        assert!(
            Path::new(&t.ytdlp_bin).is_file(),
            "yt-dlp tidak ditemukan: {}",
            t.ytdlp_bin
        );
        println!("yt-dlp: {}", t.ytdlp_bin);
        println!("whisper: {} | model: {:?}", t.whisper_bin, t.whisper_model);
    }
}
