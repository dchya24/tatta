import { Channel, invoke } from "@tauri-apps/api/core";
import type {
  ClipView,
  ConnectionInfo,
  ExportResult,
  JobEvent,
  ModelInfo,
  ProjectSummary,
  ProjectView,
  SettingsStatus,
  SystemCheck,
  StartedJob,
  TattaTransport,
  ToolsStatus,
} from "./types";

/** Transport desktop: memanggil `#[tauri::command]` di `apps/tatta-desktop`. */
export function createTauriTransport(): TattaTransport {
  // Pratinjau diputar lewat server http loopback milik backend (asset:// dan blob: tidak memutar di
  // WebKitGTK). Alamat dasarnya diambil sekali; `mediaUrl` mengembalikan "" sampai tersedia.
  let mediaBase = "";
  void invoke<string>("media_base")
    .then((b) => (mediaBase = b))
    .catch(() => undefined);
  return {
    settingsStatus: () => invoke<SettingsStatus>("settings_status"),
    saveApiKey: (key) => invoke<void>("save_api_key", { key }),
    clearApiKey: () => invoke<void>("clear_api_key"),
    setModel: (model) => invoke<void>("set_model", { model }),
    testConnection: (model) => invoke<ConnectionInfo>("test_connection", { model }),
    listModels: () => invoke<ModelInfo[]>("list_models"),
    toolsStatus: () => invoke<ToolsStatus>("tools_status"),
    updateYtdlp: () => invoke<string>("update_ytdlp"),
    systemCheck: () => invoke<SystemCheck>("system_check"),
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
    // `<base>/<id proyek>/<nama file>`; `v` memaksa muat ulang setelah render ulang.
    mediaUrl: (path, version = 0) => {
      const parts = path.split(/[\\/]/).filter(Boolean);
      const [project, file] = parts.slice(-2);
      if (!mediaBase || !project || !file) return "";
      return `${mediaBase}/${encodeURIComponent(project)}/${encodeURIComponent(file)}?v=${version}`;
    },
  };
}
