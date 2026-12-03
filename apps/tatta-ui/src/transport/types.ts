/** Kontrak antara UI dan backend (Tauri IPC sekarang, HTTP/Axum di Fase 2). PRD §3. */

/** Bentuk `TattaError` Rust yang diserialisasi (`#[serde(tag = "kind", content = "message")]`). */
export type TattaErrorKind =
  | "invalid_input"
  | "invalid_clip"
  | "external_tool"
  | "ai"
  | "io"
  | "cancelled";

export interface TattaError {
  kind: TattaErrorKind;
  message?: string;
}

export interface SettingsStatus {
  /** Apakah API key tersimpan di keychain. Nilai key tidak pernah dikirim ke UI. */
  hasKey: boolean;
  /** Model Gemini terpilih (ID huruf kecil). */
  model: string;
}

export interface ConnectionInfo {
  model: string;
  latencyMs: number;
}

export interface ModelInfo {
  id: string;
  displayName: string;
}

export type StageName =
  | "ingest"
  | "prepare"
  | "transcribe"
  | "curate"
  | "refine"
  | "reframe"
  | "render";

export type SubtitlePreset = "classic" | "bold" | "minimal" | "boxed";

export type JobSource = { kind: "file"; path: string } | { kind: "url"; url: string };

export interface StartJobRequest {
  source: JobSource;
  clipCount: number;
  minClipSecs: number;
  maxClipSecs: number;
  /** Kode bahasa 2–3 huruf, atau `null` untuk deteksi otomatis. */
  language: string | null;
  instructions: string | null;
  subtitleStyle: SubtitlePreset;
  /** Id proyek yang dilanjutkan dari checkpoint; `null` = proyek baru. */
  resumeProject: string | null;
}

export interface StartedJob {
  jobId: string;
  projectId: string;
}

export interface CandidateInfo {
  id: string;
  title: string;
  reason: string;
  /** 0–1. */
  score: number;
  startMs: number;
  endMs: number;
}

/** Event dari backend selama job berjalan (diskriminator `type`). */
export type JobEvent =
  | {
      type: "progress";
      jobId: string;
      stage: StageName;
      percent: number;
      message: string;
      clipId: string | null;
    }
  | { type: "finished"; projectId: string; outputs: string[]; candidates: CandidateInfo[] }
  | { type: "failed"; error: TattaError }
  | { type: "cancelled" };

/** Satu baris subtitle yang tampil di video (indeks dipakai saat mengirim suntingan). */
export interface CaptionLine {
  index: number;
  startMs: number;
  endMs: number;
  text: string;
}

export interface ClipView {
  id: string;
  title: string;
  reason: string;
  score: number;
  originalStartMs: number;
  originalEndMs: number;
  startMs: number;
  endMs: number;
  /** Path file klip hasil render; `null` bila belum ada. */
  outputPath: string | null;
  /** `null` = belum diputuskan. */
  approved: boolean | null;
  /** Batas atau teks sudah disunting dari hasil pipeline. */
  edited: boolean;
  lines: CaptionLine[];
}

export interface ProjectView {
  projectId: string;
  title: string;
  sourceDurationMs: number;
  /** Subtitle hanya bisa disunting bila ada transkrip. */
  hasTranscript: boolean;
  clips: ClipView[];
}

export interface RerenderRequest {
  startMs: number;
  endMs: number;
  /** Hanya baris yang berubah; `index` merujuk ke `ClipView.lines`. */
  lines: { index: number; text: string }[];
}

export interface ProjectSummary {
  projectId: string;
  title: string;
  createdMs: number;
  sourceDurationMs: number;
  clipCount: number;
  approvedCount: number;
  /** Pipeline sudah menghasilkan kandidat, jadi bisa dibuka untuk review. */
  ready: boolean;
}

export interface ExportResult {
  dir: string;
  files: string[];
}

export interface CheckItem {
  id: string;
  label: string;
  ok: boolean;
  /** Tanpa item ini job tidak bisa berjalan. */
  required: boolean;
  /** Dampak bila tidak ada. */
  impact: string;
  /** Versi terdeteksi (saat ini hanya yt-dlp), atau `null`. */
  version: string | null;
}

export interface SystemCheck {
  items: CheckItem[];
  /** Semua item wajib terpenuhi. */
  ready: boolean;
  /** Perintah pemasangan untuk OS/distro ini bila ada yang kurang. */
  installCommand: string | null;
}

export interface ToolsStatus {
  ffmpeg: boolean;
  ffprobe: boolean;
  whisperBinary: boolean;
  whisperModel: boolean;
  ytdlp: boolean;
}

export interface TattaTransport {
  settingsStatus(): Promise<SettingsStatus>;
  saveApiKey(key: string): Promise<void>;
  clearApiKey(): Promise<void>;
  setModel(model: string): Promise<void>;
  testConnection(model: string): Promise<ConnectionInfo>;
  listModels(): Promise<ModelInfo[]>;
  toolsStatus(): Promise<ToolsStatus>;
  /** Memperbarui yt-dlp ke rilis resmi terbaru; mengembalikan versi terpasang. */
  updateYtdlp(): Promise<string>;
  /** Pemeriksaan kesiapan sistem untuk layar Persiapan. */
  systemCheck(): Promise<SystemCheck>;
  /** Dialog pemilih file native; `null` bila dibatalkan. */
  pickVideo(): Promise<string | null>;
  /** Memulai job; event berikutnya dikirim ke `onEvent`. Menolak bila request tidak valid. */
  startJob(request: StartJobRequest, onEvent: (e: JobEvent) => void): Promise<StartedJob>;
  cancelJob(jobId: string): Promise<boolean>;
  /** Riwayat proyek, terbaru dulu. */
  listProjects(): Promise<ProjectSummary[]>;
  openProject(projectId: string): Promise<ProjectView>;
  /** `true` setuju, `false` tolak, `null` kosongkan keputusan. */
  setClipApproval(projectId: string, clipId: string, approved: boolean | null): Promise<void>;
  /** Render ulang satu klip; progres lewat `onEvent`, hasil akhirnya `ClipView` terbaru. */
  rerenderClip(
    projectId: string,
    clipId: string,
    request: RerenderRequest,
    onEvent: (e: JobEvent) => void,
  ): Promise<ClipView>;
  /** Salin klip yang disetujui ke folder pilihan (dialog native); `null` bila dibatalkan. */
  exportApproved(projectId: string): Promise<ExportResult | null>;
  /** URL yang bisa dimuat `<video>` untuk file klip; `""` bila pratinjau tidak tersedia. */
  mediaUrl(path: string, version?: number): string;
}
