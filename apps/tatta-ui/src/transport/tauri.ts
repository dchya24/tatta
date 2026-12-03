import { Channel, convertFileSrc, invoke } from "@tauri-apps/api/core";
import type {
  ClipView,
  ConnectionInfo,
  ExportResult,
  JobEvent,
  ModelInfo,
  ProjectSummary,
  ProjectView,
  SettingsStatus,
  StartedJob,
  TattaTransport,
  ToolsStatus,
} from "./types";

/** Transport desktop: memanggil `#[tauri::command]` di `apps/tatta-desktop`. */
export function createTauriTransport(): TattaTransport {
  return {
    settingsStatus: () => invoke<SettingsStatus>("settings_status"),
    saveApiKey: (key) => invoke<void>("save_api_key", { key }),
    clearApiKey: () => invoke<void>("clear_api_key"),
    setModel: (model) => invoke<void>("set_model", { model }),
    testConnection: (model) => invoke<ConnectionInfo>("test_connection", { model }),
    listModels: () => invoke<ModelInfo[]>("list_models"),
    toolsStatus: () => invoke<ToolsStatus>("tools_status"),
    pickVideo: () => invoke<string | null>("pick_video"),
    startJob: (request, onEvent) => {
      const channel = new Channel<JobEvent>();
      channel.onmessage = onEvent;
      return invoke<StartedJob>("start_job", { request, onEvent: channel });
    },
    cancelJob: (jobId) => invoke<boolean>("cancel_job", { jobId }),
    listProjects: () => invoke<ProjectSummary[]>("list_project_history"),
    openProject: (projectId) => invoke<ProjectView>("open_project", { projectId }),
    setClipApproval: (projectId, clipId, approved) =>
      invoke<void>("set_clip_approval", { projectId, clipId, approved }),
    rerenderClip: (projectId, clipId, request, onEvent) => {
      const channel = new Channel<JobEvent>();
      channel.onmessage = onEvent;
      return invoke<ClipView>("rerender_clip", { projectId, clipId, request, onEvent: channel });
    },
    exportApproved: (projectId) => invoke<ExportResult | null>("export_approved", { projectId }),
    // Protokol asset Tauri (dibatasi ke folder proyek). `v` memaksa muat ulang setelah render ulang.
    mediaUrl: (path, version = 0) => `${convertFileSrc(path)}?v=${version}`,
  };
}
