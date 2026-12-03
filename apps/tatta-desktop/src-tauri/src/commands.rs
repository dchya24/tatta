//! `#[tauri::command]` untuk pengaturan. Semua panggilan keychain berjalan di thread blocking
//! karena dapat menunggu dialog OS. Error dikirim sebagai `TattaError` (serializable).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use serde::Serialize;
use tatta_ai::AiError;
use tatta_core::media::encoder::detect_best;
use tatta_core::store::{JobStore, SqliteStore};
use tatta_core::tools::probe_tool_at;
use tatta_types::{JobStatus, TattaError};
use tauri::ipc::Channel;
use tauri::{AppHandle, State};

use crate::jobs::{
    EventSender, JobEvent, JobManager, JobRun, SinkAdapter, StartJobRequest, ToolPaths, now_ms,
    outcome_event, run_job, validate_request,
};
use crate::review::{
    ClipView, ExportResult, Project, ProjectSummary, ProjectView, RerenderRequest, list_projects,
};
use crate::settings::{Settings, SettingsStatus};

type Shared<'a> = State<'a, Arc<Settings>>;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionDto {
    model: String,
    latency_ms: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDto {
    id: String,
    display_name: String,
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, TattaError> + Send + 'static,
) -> Result<T, TattaError> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| TattaError::Io(format!("tugas latar belakang gagal: {e}")))?
}

/// Pesan yang ramah untuk galat AI yang umum; sisanya memakai teks standar.
fn ai_error(e: AiError) -> TattaError {
    match e {
        AiError::Auth => {
            TattaError::Ai("API key ditolak (tidak valid atau tidak punya akses)".into())
        }
        other => TattaError::from(other),
    }
}

#[tauri::command]
pub async fn settings_status(settings: Shared<'_>) -> Result<SettingsStatus, TattaError> {
    let s = settings.inner().clone();
    blocking(move || s.status()).await
}

#[tauri::command]
pub async fn save_api_key(settings: Shared<'_>, key: String) -> Result<(), TattaError> {
    let s = settings.inner().clone();
    blocking(move || s.save_api_key(&key)).await
}

#[tauri::command]
pub async fn clear_api_key(settings: Shared<'_>) -> Result<(), TattaError> {
    let s = settings.inner().clone();
    blocking(move || s.clear_api_key()).await
}

#[tauri::command]
pub async fn set_model(settings: Shared<'_>, model: String) -> Result<(), TattaError> {
    let s = settings.inner().clone();
    blocking(move || s.set_model(&model)).await
}

#[tauri::command]
pub async fn test_connection(
    settings: Shared<'_>,
    model: String,
) -> Result<ConnectionDto, TattaError> {
    let s = settings.inner().clone();
    let provider = blocking(move || s.provider(&model)).await?;
    let started = Instant::now();
    let info = provider.test_connection().await.map_err(ai_error)?;
    Ok(ConnectionDto {
        model: info.model,
        latency_ms: started.elapsed().as_millis() as u64,
    })
}

#[tauri::command]
pub async fn list_models(settings: Shared<'_>) -> Result<Vec<ModelDto>, TattaError> {
    let s = settings.inner().clone();
    let model = s.model();
    let provider = blocking(move || s.provider(&model)).await?;
    let models = provider.list_models().await.map_err(ai_error)?;
    Ok(models
        .into_iter()
        .map(|m| ModelDto {
            id: m.id,
            display_name: m.display_name,
        })
        .collect())
}

/// Lokasi data aplikasi.
pub struct AppPaths {
    pub projects_dir: PathBuf,
    /// Alat hasil pembaruan pengguna (yt-dlp), lebih diutamakan daripada bawaan paket.
    pub bin_dir: PathBuf,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedJob {
    job_id: String,
    project_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolsStatusDto {
    ffmpeg: bool,
    ffprobe: bool,
    whisper_binary: bool,
    whisper_model: bool,
    ytdlp: bool,
}

#[tauri::command]
pub async fn tools_status(
    tools: State<'_, ToolPaths>,
    paths: State<'_, AppPaths>,
) -> Result<ToolsStatusDto, TattaError> {
    let t = tools.with_updated_ytdlp(&paths.bin_dir);
    blocking(move || {
        let ok = |name: &str, bin: &str| probe_tool_at(name, bin).version.is_some();
        Ok(ToolsStatusDto {
            ffmpeg: ok("ffmpeg", "ffmpeg"),
            ffprobe: ok("ffprobe", "ffprobe"),
            whisper_binary: ok("whisper-cli", &t.whisper_bin),
            whisper_model: t.whisper_model.is_some(),
            ytdlp: ok("yt-dlp", &t.ytdlp_bin),
        })
    })
    .await
}

/// Memperbarui yt-dlp ke rilis resmi terbaru (hanya atas permintaan pengguna). Mengembalikan
/// versi yang terpasang. Job yang sedang berjalan tetap memakai biner lama.
#[tauri::command]
pub async fn update_ytdlp(paths: State<'_, AppPaths>) -> Result<String, TattaError> {
    let (_, version) = tatta_core::ingest::ytdlp_update::download_latest(
        &paths.bin_dir,
        tatta_core::ingest::ytdlp_update::LATEST_BASE_URL,
        std::env::consts::OS,
        std::env::consts::ARCH,
    )
    .await?;
    Ok(version)
}

/// Pemeriksaan kesiapan sistem untuk layar Persiapan.
#[tauri::command]
pub async fn system_check(
    settings: Shared<'_>,
    tools: State<'_, ToolPaths>,
    paths: State<'_, AppPaths>,
) -> Result<crate::system_check::SystemCheck, TattaError> {
    let s = settings.inner().clone();
    let t = tools.with_updated_ytdlp(&paths.bin_dir);
    let updated = t.ytdlp_bin != tools.ytdlp_bin;
    blocking(move || {
        let whisper = probe_tool_at("whisper-cli", &t.whisper_bin)
            .version
            .is_some()
            && t.whisper_model.is_some();
        let ytdlp = probe_tool_at("yt-dlp", &t.ytdlp_bin).version.map(|v| {
            if updated {
                format!("{v} (diperbarui)")
            } else {
                v
            }
        });
        Ok(crate::system_check::gather(
            whisper,
            ytdlp,
            s.keychain_usable(),
        ))
    })
    .await
}

/// Dialog pemilih file video (native). Mengembalikan `None` bila dibatalkan.
#[tauri::command]
pub async fn pick_video(app: AppHandle) -> Result<Option<String>, TattaError> {
    use tauri_plugin_dialog::DialogExt;
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("Video", &["mp4", "mov", "mkv", "webm"])
            .blocking_pick_file()
    })
    .await
    .map_err(|e| TattaError::Io(format!("dialog gagal: {e}")))?;
    Ok(picked
        .and_then(|p| p.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned()))
}

/// Memulai job di latar belakang. Progres dan hasil akhir dikirim lewat `on_event`.
#[tauri::command]
pub async fn start_job(
    settings: Shared<'_>,
    jobs: State<'_, JobManager>,
    paths: State<'_, AppPaths>,
    tools: State<'_, ToolPaths>,
    request: StartJobRequest,
    on_event: Channel<JobEvent>,
) -> Result<StartedJob, TattaError> {
    let job = validate_request(&request, &paths.projects_dir, now_ms())?;
    let s = settings.inner().clone();
    let model = s.model();
    let model_for_provider = model.clone();
    let curator = blocking(move || s.provider(&model_for_provider)).await?;
    let encoder = detect_best().await;

    let sender: Arc<dyn EventSender> = Arc::new(on_event);
    let project_id = job.project_id.clone();
    let started = StartedJob {
        job_id: project_id.clone(),
        project_id: project_id.clone(),
    };

    let run = JobRun {
        job: job.clone(),
        model,
        curator,
        tools: tools.with_updated_ytdlp(&paths.bin_dir),
        encoder,
    };
    let run_sender = sender.clone();
    let run_id = project_id.clone();
    let cancel_dir = job.project_dir.clone();
    let cancel_id = project_id.clone();
    jobs.start(
        &project_id,
        async move {
            let sink = SinkAdapter(run_sender.clone());
            let res = run_job(run, &sink).await;
            run_sender.send(outcome_event(&run_id, res));
        },
        move || {
            // Dibatalkan: tandai di store (resume tetap mungkin) lalu beri tahu UI.
            if let Ok(store) = SqliteStore::open(&cancel_dir.join("job.db")) {
                let _ = store.finish(&cancel_id, JobStatus::Cancelled, None);
            }
            sender.send(JobEvent::Cancelled);
        },
    )?;
    Ok(started)
}

/// Membatalkan job aktif. `false` bila tidak ada job dengan id itu.
#[tauri::command]
pub fn cancel_job(jobs: State<'_, JobManager>, job_id: String) -> bool {
    jobs.cancel(&job_id)
}

/// Mencegah dua render ulang berjalan bersamaan (ffmpeg memakai CPU/GPU penuh).
#[derive(Default)]
pub struct ReviewLock(pub tokio::sync::Mutex<()>);

/// Alamat dasar server media lokal untuk pratinjau (`http://127.0.0.1:<port>/<token>`).
#[tauri::command]
pub fn media_base(media: State<'_, crate::media::MediaServer>) -> String {
    media.base.clone()
}

/// Riwayat proyek, terbaru dulu.
#[tauri::command]
pub async fn list_project_history(
    paths: State<'_, AppPaths>,
) -> Result<Vec<ProjectSummary>, TattaError> {
    let dir = paths.projects_dir.clone();
    blocking(move || Ok(list_projects(&dir))).await
}

/// Membuka proyek yang sudah selesai untuk direview.
#[tauri::command]
pub async fn open_project(
    paths: State<'_, AppPaths>,
    project_id: String,
) -> Result<ProjectView, TattaError> {
    let dir = paths.projects_dir.clone();
    blocking(move || Project::open(&dir, &project_id)?.view()).await
}

/// Menyetujui (`true`), menolak (`false`), atau mengosongkan (`null`) keputusan sebuah klip.
#[tauri::command]
pub async fn set_clip_approval(
    paths: State<'_, AppPaths>,
    project_id: String,
    clip_id: String,
    approved: Option<bool>,
) -> Result<(), TattaError> {
    let dir = paths.projects_dir.clone();
    blocking(move || Project::open(&dir, &project_id)?.set_approval(&clip_id, approved)).await
}

/// Mengekspor klip yang disetujui ke folder pilihan pengguna (dialog native). `None` bila dialog
/// dibatalkan.
#[tauri::command]
pub async fn export_approved(
    app: AppHandle,
    paths: State<'_, AppPaths>,
    project_id: String,
) -> Result<Option<ExportResult>, TattaError> {
    use tauri_plugin_dialog::DialogExt;
    let dir = paths.projects_dir.clone();
    // Validasi proyek sebelum membuka dialog.
    let project = blocking(move || Project::open(&dir, &project_id)).await?;
    let picked =
        tauri::async_runtime::spawn_blocking(move || app.dialog().file().blocking_pick_folder())
            .await
            .map_err(|e| TattaError::Io(format!("dialog gagal: {e}")))?;
    let Some(dest) = picked.and_then(|p| p.into_path().ok()) else {
        return Ok(None);
    };
    blocking(move || project.export_approved(&dest).map(Some)).await
}

/// Render ulang satu klip dengan batas dan teks subtitle yang disunting. Progres dikirim lewat
/// `on_event`; hasil akhirnya `ClipView` terbaru.
#[tauri::command]
pub async fn rerender_clip(
    paths: State<'_, AppPaths>,
    jobs: State<'_, JobManager>,
    lock: State<'_, ReviewLock>,
    project_id: String,
    clip_id: String,
    request: RerenderRequest,
    on_event: Channel<JobEvent>,
) -> Result<ClipView, TattaError> {
    if jobs.is_running() {
        return Err(TattaError::InvalidInput(
            "tunggu job yang sedang berjalan selesai".into(),
        ));
    }
    let _guard = lock
        .0
        .try_lock()
        .map_err(|_| TattaError::InvalidInput("render ulang lain sedang berjalan".into()))?;
    let dir = paths.projects_dir.clone();
    let project = blocking(move || Project::open(&dir, &project_id)).await?;
    let encoder = detect_best().await;
    let sender: Arc<dyn EventSender> = Arc::new(on_event);
    project
        .rerender(&clip_id, &request, &SinkAdapter(sender), encoder)
        .await
}
