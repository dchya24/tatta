//! Runtime desktop Tatta (Tauri v2): membungkus `tatta-core`/`tatta-ai` lewat IPC commands.
//! Logika bisnis tetap di crate core; di sini hanya adaptor tipis (PRD §3, aturan arsitektur 1).

mod commands;
mod jobs;
mod media;
mod review;
mod settings;
mod system_check;

use std::sync::Arc;

use tatta_core::secrets::KeyringStore;
use tauri::Manager;

use commands::{AppPaths, ReviewLock};
use jobs::{JobManager, ToolPaths};
use settings::Settings;

/// Nama layanan di keychain OS (sama dengan identifier aplikasi).
const KEYCHAIN_SERVICE: &str = "app.tatta.desktop";

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let config_dir = app.path().app_config_dir()?;
            let settings = Settings::new(
                Arc::new(KeyringStore::new(KEYCHAIN_SERVICE)),
                config_dir.join("config.json"),
            );
            app.manage(Arc::new(settings));
            app.manage(JobManager::default());
            app.manage(ReviewLock::default());
            // Model whisper hasil bundling ada di folder resource; sidecar di sebelah executable.
            let resources: Vec<_> = app.path().resource_dir().into_iter().collect();
            app.manage(ToolPaths::from_env_with(&resources));
            let projects_dir = app.path().app_data_dir()?.join("projects");
            // Pratinjau klip lewat http loopback (asset:// dan blob: tidak memutar di WebKitGTK).
            let media = media::MediaServer::start(projects_dir.clone())
                .map_err(|e| format!("server media gagal dimulai: {e}"))?;
            app.manage(media);
            let bin_dir = app.path().app_data_dir()?.join("bin");
            app.manage(AppPaths {
                projects_dir,
                bin_dir,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::settings_status,
            commands::save_api_key,
            commands::clear_api_key,
            commands::set_model,
            commands::test_connection,
            commands::list_models,
            commands::tools_status,
            commands::system_check,
            commands::update_ytdlp,
            commands::pick_video,
            commands::start_job,
            commands::cancel_job,
            commands::list_project_history,
            commands::open_project,
            commands::set_clip_approval,
            commands::rerender_clip,
            commands::export_approved,
            commands::media_base,
        ])
        .run(tauri::generate_context!())
        .expect("gagal menjalankan aplikasi Tatta");
}
