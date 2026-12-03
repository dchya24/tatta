import type {
  CandidateInfo,
  ClipView,
  ConnectionInfo,
  JobEvent,
  ModelInfo,
  ProjectView,
  RerenderRequest,
  SettingsStatus,
  StageName,
  StartedJob,
  SystemCheck,
  StartJobRequest,
  TattaError,
  TattaTransport,
  ToolsStatus,
} from "./types";

const delay = (ms: number) => new Promise((r) => setTimeout(r, ms));
const fail = (kind: TattaError["kind"], message: string): never => {
  throw { kind, message } satisfies TattaError;
};

/** Transport tiruan untuk pengembangan di browser (tanpa Tauri) dan tes. Menyimpan di memori. */
const STAGE_ORDER: StageName[] = ["ingest", "prepare", "transcribe", "curate", "refine", "reframe", "render"];

export interface MockOptions {
  latencyMs?: number;
  /** Jeda antar event progres job tiruan. */
  stepMs?: number;
  /** `blocked` meniru mesin tanpa ffmpeg/keychain (layar Persiapan memblokir). Default `ok`. */
  setup?: "ok" | "blocked";
}

export function createMockTransport(opts: MockOptions | number = {}): TattaTransport {
  const { latencyMs = 250, stepMs = 350, setup = "ok" } = typeof opts === "number" ? { latencyMs: opts } : opts;
  let projectCounter = 0;
  // Stage yang sudah selesai per proyek: dipakai untuk meniru resume dari checkpoint.
  const completed = new Map<string, number>();
  const active = new Map<string, { cancel: () => void }>();
  const projects = new Map<string, ProjectView>();
  const createdAt = new Map<string, number>();
  let ytdlpVersion = "2026.11.23";
  const SOURCE_MS = 1_800_000;

  const makeClip = (c: CandidateInfo, i: number, projectId: string): ClipView => ({
    id: c.id,
    title: c.title,
    reason: c.reason,
    score: c.score,
    originalStartMs: c.startMs,
    originalEndMs: c.endMs,
    startMs: c.startMs,
    endMs: c.endMs,
    outputPath: `/data/projects/${projectId}/0${i + 1}_klip.mp4`,
    approved: null,
    edited: false,
    lines: [
      "Halo semua, selamat datang kembali",
      "hari ini kita bahas satu topik penting",
      "yang sering dianggap sepele orang",
    ].map((text, index) => ({
      index,
      text,
      startMs: c.startMs + index * 4_000,
      endMs: c.startMs + index * 4_000 + 3_500,
    })),
  });
  let key: string | null = null;
  let model = "gemini-3.5-flash-lite";
  const models: ModelInfo[] = [
    { id: "gemini-3.5-flash", displayName: "Gemini 3.5 Flash" },
    { id: "gemini-3.5-flash-lite", displayName: "Gemini 3.5 Flash Lite" },
    { id: "gemini-3.8-flash", displayName: "Gemini 3.8 Flash" },
  ];

  return {
    async settingsStatus(): Promise<SettingsStatus> {
      await delay(latencyMs / 2);
      return { hasKey: key !== null, model };
    },
    async saveApiKey(k) {
      await delay(latencyMs);
      if (!k.trim()) fail("invalid_input", "API key kosong");
      key = k.trim();
    },
    async clearApiKey() {
      await delay(latencyMs);
      key = null;
    },
    async setModel(m) {
      await delay(latencyMs / 2);
      model = m;
    },
    async testConnection(m): Promise<ConnectionInfo> {
      await delay(latencyMs * 2);
      if (key === null) fail("invalid_input", "API key Gemini belum diatur");
      if (key === "bad") fail("ai", "API key ditolak (tidak valid atau tidak punya akses)");
      if (!models.some((x) => x.id === m)) fail("ai", `model tidak tersedia: ${m}`);
      return { model: m, latencyMs: Math.round(latencyMs * 2) };
    },
    async listModels() {
      await delay(latencyMs);
      if (key === null) fail("invalid_input", "API key Gemini belum diatur");
      return models;
    },
    async toolsStatus(): Promise<ToolsStatus> {
      await delay(latencyMs / 2);
      return { ffmpeg: true, ffprobe: true, whisperBinary: true, whisperModel: false, ytdlp: true };
    },
    async updateYtdlp(): Promise<string> {
      await delay(latencyMs * 2);
      ytdlpVersion = "2026.12.03 (diperbarui)";
      return "2026.12.03";
    },
    async systemCheck(): Promise<SystemCheck> {
      await delay(latencyMs / 2);
      const blocked = setup === "blocked";
      const items = [
        { id: "ffmpeg", label: "FFmpeg dan ffprobe", ok: !blocked, required: true, version: null, impact: "Tanpa FFmpeg, video tidak bisa dibaca, dipotong, atau dirender." },
        { id: "x264", label: "FFmpeg dengan encoder libx264", ok: !blocked, required: true, version: null, impact: "Render MP4 H.264 gagal (ffmpeg dibangun tanpa libx264)." },
        { id: "keychain", label: "Keychain sistem (secret service)", ok: true, required: true, version: null, impact: "API key Gemini tidak bisa disimpan." },
        { id: "ytdlp", label: "yt-dlp", ok: true, required: false, version: ytdlpVersion, impact: "Impor dari URL YouTube tidak tersedia." },
        { id: "gstreamer", label: "Plugin GStreamer (pratinjau video)", ok: false, required: false, version: null,
 impact: "Pratinjau klip di aplikasi bisa hitam atau membuat tampilan macet." },
      ];
      return {
        items,
        ready: !blocked,
        installCommand: blocked ? "sudo pacman -S ffmpeg gst-plugins-good gst-libav" : "sudo pacman -S gst-plugins-good gst-libav",
      };
    },
    async pickVideo() {
      await delay(latencyMs);
      return "/home/pengguna/Video/podcast-episode-12.mp4";
    },
    async startJob(request: StartJobRequest, onEvent: (e: JobEvent) => void): Promise<StartedJob> {
      await delay(latencyMs / 2);
      if (key === null) fail("invalid_input", "API key Gemini belum diatur");
      if (active.size > 0) fail("invalid_input", "sudah ada job yang sedang berjalan");
      if (request.source.kind === "file" && !request.source.path.trim()) fail("invalid_input", "file belum dipilih");
      if (request.source.kind === "url" && !/^https:\/\/(www\.)?(youtube\.com|youtu\.be)\//.test(request.source.url)) {
        fail("invalid_input", "bukan URL video YouTube");
      }
      const projectId = request.resumeProject ?? `proj-${Date.now()}-${++projectCounter}`;
      const failAtCurate =
        request.source.kind === "url" && request.source.url.includes("gagal") && !request.resumeProject;
      const startIndex = request.resumeProject ? (completed.get(projectId) ?? 0) : 0;

      let cancelled = false;
      const timers: ReturnType<typeof setTimeout>[] = [];
      const at = (ms: number, fn: () => void) => timers.push(setTimeout(() => !cancelled && fn(), ms));
      const emit = (stage: StageName, percent: number, message: string) =>
        onEvent({ type: "progress", jobId: projectId, stage, percent, message, clipId: null });
      active.set(projectId, {
        cancel: () => {
          cancelled = true;
          timers.forEach(clearTimeout);
          active.delete(projectId);
          onEvent({ type: "cancelled" });
        },
      });

      let t = 0;
      STAGE_ORDER.forEach((stage, i) => {
        if (i < startIndex) {
          at((t += stepMs / 2), () => emit(stage, 100, "hasil tersimpan"));
          return;
        }
        const steps = stage === "render" || stage === "reframe" ? 3 : 2;
        for (let c = 1; c <= steps; c++) {
          const label = stage === "render" || stage === "reframe" ? `${stage} ${c}/${steps}: Klip ${c}` : stage;
          for (const pct of [0, 50, 100]) {
            at((t += stepMs), () => emit(stage, pct, label));
          }
        }
        at(t, () => completed.set(projectId, i + 1));
        if (stage === "curate" && failAtCurate) {
          at((t += stepMs), () => {
            active.delete(projectId);
            onEvent({ type: "failed", error: { kind: "ai", message: "HTTP 503: model sedang sibuk" } });
          });
          t = Number.POSITIVE_INFINITY;
        }
      });
      if (Number.isFinite(t)) {
        const candidates: CandidateInfo[] = [1, 2, 3].map((n) => ({
          id: `clip-0${n}`,
          title: `Momen menarik nomor ${n}`,
          reason: "Hook kuat di detik pertama dan pemikiran yang utuh.",
          score: 1 - n * 0.05,
          startMs: n * 60_000,
          endMs: n * 60_000 + 45_000,
        }));
        at((t += stepMs), () => {
          active.delete(projectId);
          completed.delete(projectId);
          createdAt.set(projectId, Date.now());
          projects.set(projectId, {
            projectId,
            title: "Episode contoh",
            sourceDurationMs: SOURCE_MS,
            hasTranscript: true,
            clips: candidates.map((c, i) => makeClip(c, i, projectId)),
          });
          onEvent({
            type: "finished",
            projectId,
            outputs: candidates.map((_c, i) => `/data/projects/${projectId}/0${i + 1}_klip.mp4`),
            candidates,
          });
        });
      }
      return { jobId: projectId, projectId };
    },
    async cancelJob(jobId) {
      const a = active.get(jobId);
      a?.cancel();
      return a !== undefined;
    },
    async openProject(projectId) {
      await delay(latencyMs / 2);
      const p = projects.get(projectId);
      if (!p) fail("invalid_input", "proyek tidak ditemukan atau belum selesai diproses");
      return structuredClone(p as ProjectView);
    },
    async listProjects() {
      await delay(latencyMs / 4);
      return [...projects.values()]
        .map((p) => ({
          projectId: p.projectId,
          title: p.title,
          createdMs: createdAt.get(p.projectId) ?? 0,
          sourceDurationMs: p.sourceDurationMs,
          clipCount: p.clips.length,
          approvedCount: p.clips.filter((c) => c.approved === true).length,
          ready: true,
        }))
        .reverse();
    },
    async setClipApproval(projectId, clipId, approved) {
      await delay(latencyMs / 4);
      const clip = projects.get(projectId)?.clips.find((c) => c.id === clipId);
      if (!clip) fail("invalid_input", `klip tidak ditemukan: ${clipId}`);
      (clip as ClipView).approved = approved;
    },
    async rerenderClip(projectId, clipId, request: RerenderRequest, onEvent) {
      const project = projects.get(projectId);
      const clip = project?.clips.find((c) => c.id === clipId);
      if (!project || !clip) fail("invalid_input", `klip tidak ditemukan: ${clipId}`);
      const { startMs, endMs } = request;
      const len = endMs - startMs;
      if (endMs <= startMs) fail("invalid_input", "akhir klip harus setelah awal");
      if (len < 1_000 || len > 600_000) fail("invalid_input", "durasi klip harus antara 1 detik dan 10 menit");
      if (endMs > SOURCE_MS) fail("invalid_input", "akhir klip melewati durasi video sumber");
      const target = clip as ClipView;
      for (const e of request.lines) {
        if (!target.lines[e.index]) fail("invalid_input", `baris subtitle ${e.index} tidak ada`);
      }
      for (const pct of [0, 50, 100]) {
        await delay(stepMs);
        onEvent({ type: "progress", jobId: projectId, stage: "render", percent: pct, message: `merender 1/1: ${target.title}`, clipId });
      }
      target.startMs = startMs;
      target.endMs = endMs;
      for (const e of request.lines) (target.lines[e.index] as ClipView["lines"][number]).text = e.text;
      target.edited = true;
      return structuredClone(target);
    },
    async exportApproved(projectId) {
      await delay(latencyMs / 2);
      const project = projects.get(projectId) ?? fail("invalid_input", "proyek tidak ditemukan");
      const files = project.clips
        .map((c, i) => ({ c, i }))
        .filter(({ c }) => c.approved === true)
        .map(({ c, i }) => `/mock/export/${String(i + 1).padStart(2, "0")}_${c.id}.mp4`);
      if (files.length === 0) fail("invalid_input", "belum ada klip yang disetujui untuk diekspor");
      return { dir: "/mock/export", files };
    },
    // Tidak ada file video nyata di mode mock.
    mediaUrl: () => "",
  };
}
