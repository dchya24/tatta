import type { ClipView, RerenderRequest } from "../../transport";

const MIN_LEN_MS = 1_000;
const MAX_LEN_MS = 600_000;

/** Suntingan yang belum diterapkan pada satu klip. */
export interface ClipDraft {
  startMs: number;
  endMs: number;
  /** Teks baris yang diubah, per indeks baris. */
  lineText: Record<number, string>;
}

export function initialDraft(c: ClipView): ClipDraft {
  return { startMs: c.startMs, endMs: c.endMs, lineText: {} };
}

const words = (s: string) => s.split(/\s+/).filter(Boolean).join(" ");

/**
 * Menggeser awal/akhir klip. Hasil dijepit ke [0, durasi sumber] dan panjang klip tetap
 * 1 detik–10 menit, sehingga tombol tidak pernah menghasilkan batas yang ditolak backend.
 */
export function nudgeBound(
  draft: ClipDraft,
  which: "start" | "end",
  deltaMs: number,
  sourceDurationMs: number,
): ClipDraft {
  if (which === "start") {
    const lo = Math.max(0, draft.endMs - MAX_LEN_MS);
    const hi = draft.endMs - MIN_LEN_MS;
    return { ...draft, startMs: Math.min(hi, Math.max(lo, draft.startMs + deltaMs)) };
  }
  const lo = draft.startMs + MIN_LEN_MS;
  const hi = Math.min(sourceDurationMs, draft.startMs + MAX_LEN_MS);
  return { ...draft, endMs: Math.max(lo, Math.min(hi, draft.endMs + deltaMs)) };
}

export function setLineText(draft: ClipDraft, index: number, text: string): ClipDraft {
  return { ...draft, lineText: { ...draft.lineText, [index]: text } };
}

/** Baris yang benar-benar berubah (spasi ekstra diabaikan). */
export function changedLines(c: ClipView, d: ClipDraft): { index: number; text: string }[] {
  return c.lines
    .filter((l) => d.lineText[l.index] !== undefined && words(d.lineText[l.index] ?? "") !== words(l.text))
    .map((l) => ({ index: l.index, text: (d.lineText[l.index] ?? "").trim() }));
}

export function isDirty(c: ClipView, d: ClipDraft): boolean {
  return d.startMs !== c.startMs || d.endMs !== c.endMs || changedLines(c, d).length > 0;
}

export function toRequest(c: ClipView, d: ClipDraft): RerenderRequest {
  return { startMs: d.startMs, endMs: d.endMs, lines: changedLines(c, d) };
}

/** Pesan galat untuk draft (mis. batas diketik manual), atau `null`. */
export function draftProblem(d: ClipDraft, sourceDurationMs: number): string | null {
  const len = d.endMs - d.startMs;
  if (d.startMs < 0 || d.endMs > sourceDurationMs) return "Batas klip di luar durasi video.";
  if (len < MIN_LEN_MS || len > MAX_LEN_MS) return "Durasi klip harus antara 1 detik dan 10 menit.";
  return null;
}

/** 65_300 → "1:05.3". */
export function formatSeconds(ms: number): string {
  const tenths = Math.max(0, Math.round(ms / 100));
  const m = Math.floor(tenths / 600);
  const s = Math.floor((tenths % 600) / 10);
  return `${m}:${String(s).padStart(2, "0")}.${tenths % 10}`;
}

/** Ringkasan keputusan untuk header halaman. */
export function approvalSummary(clips: Pick<ClipView, "approved">[]): {
  approved: number;
  rejected: number;
  pending: number;
} {
  const approved = clips.filter((c) => c.approved === true).length;
  const rejected = clips.filter((c) => c.approved === false).length;
  return { approved, rejected, pending: clips.length - approved - rejected };
}
