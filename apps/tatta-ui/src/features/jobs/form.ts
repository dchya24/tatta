import type { StartJobRequest, SubtitlePreset, ToolsStatus } from "../../transport";

export interface JobForm {
  sourceKind: "file" | "url";
  path: string;
  url: string;
  clipCount: number;
  minClipSecs: number;
  maxClipSecs: number;
  /** "auto" atau kode 2–3 huruf. */
  language: string;
  instructions: string;
  subtitleStyle: SubtitlePreset;
}

export const defaultForm: JobForm = {
  sourceKind: "file",
  path: "",
  url: "",
  clipCount: 3,
  minClipSecs: 20,
  maxClipSecs: 90,
  language: "auto",
  instructions: "",
  subtitleStyle: "classic",
};

export const SUBTITLE_PRESETS: { id: SubtitlePreset; label: string }[] = [
  { id: "classic", label: "Klasik — putih, sorotan kuning" },
  { id: "bold", label: "Tebal — kapital, sorotan hijau" },
  { id: "minimal", label: "Minimal — kecil dan tipis" },
  { id: "boxed", label: "Kotak — di atas latar gelap" },
];

export const LANGUAGES: { id: string; label: string }[] = [
  { id: "auto", label: "Otomatis" },
  { id: "id", label: "Indonesia" },
  { id: "en", label: "Inggris" },
];

const YOUTUBE_URL = /^https:\/\/(www\.|m\.|music\.)?(youtube\.com|youtu\.be)\/\S+$/i;

/** Pesan galat untuk form, atau `null` bila valid. Backend memvalidasi ulang (otoritatif). */
export function validateForm(f: JobForm): string | null {
  if (f.sourceKind === "file" && !f.path.trim()) return "Pilih file video terlebih dahulu.";
  if (f.sourceKind === "url" && !YOUTUBE_URL.test(f.url.trim())) {
    return "Masukkan URL video YouTube yang lengkap (https://…).";
  }
  if (!Number.isInteger(f.clipCount) || f.clipCount < 1 || f.clipCount > 10) {
    return "Jumlah klip harus 1–10.";
  }
  if (
    !Number.isInteger(f.minClipSecs) ||
    !Number.isInteger(f.maxClipSecs) ||
    f.minClipSecs < 1 ||
    f.minClipSecs >= f.maxClipSecs ||
    f.maxClipSecs > 600
  ) {
    return "Durasi klip: minimal harus lebih kecil dari maksimal (maks 600 detik).";
  }
  if (f.instructions.length > 1000) return "Instruksi maksimal 1000 karakter.";
  return null;
}

/**
 * Alasan job pasti gagal karena alat wajib tidak ada, atau `null`. Transkripsi (whisper) bukan
 * penghalang: tanpa itu job tetap jalan tanpa subtitle.
 */
export function toolBlocker(sourceKind: JobForm["sourceKind"], tools: ToolsStatus | null): string | null {
  if (!tools) return null;
  if (!tools.ffmpeg || !tools.ffprobe) return "FFmpeg/ffprobe tidak ditemukan di PATH.";
  if (sourceKind === "url" && !tools.ytdlp) {
    return "yt-dlp tidak ditemukan. Jalankan scripts/setup-models.sh ytdlp (atau set TATTA_YTDLP_BIN), lalu mulai ulang aplikasi.";
  }
  return null;
}

export function buildRequest(f: JobForm): StartJobRequest {
  const instructions = f.instructions.trim();
  return {
    source:
      f.sourceKind === "file"
        ? { kind: "file", path: f.path.trim() }
        : { kind: "url", url: f.url.trim() },
    clipCount: f.clipCount,
    minClipSecs: f.minClipSecs,
    maxClipSecs: f.maxClipSecs,
    language: f.language === "auto" ? null : f.language,
    instructions: instructions === "" ? null : instructions,
    subtitleStyle: f.subtitleStyle,
    resumeProject: null,
  };
}

/** 83000 → "1:23". */
export function formatClock(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000));
  const m = Math.floor(total / 60);
  const s = total % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

export function fileName(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}
