import type { CheckItem, SystemCheck, TattaError } from "../../transport";

/** Item wajib yang belum terpenuhi: job tidak bisa berjalan. */
export const blockingItems = (c: SystemCheck): CheckItem[] => c.items.filter((i) => i.required && !i.ok);

/** Item opsional yang belum terpenuhi: fitur tertentu tidak tersedia. */
export const optionalGaps = (c: SystemCheck): CheckItem[] => c.items.filter((i) => !i.required && !i.ok);

export function summaryText(c: SystemCheck): string {
  const b = blockingItems(c).length;
  const o = optionalGaps(c).length;
  if (b > 0) return `${b} syarat wajib belum terpenuhi`;
  if (o > 0) return `Siap dipakai; ${o} komponen opsional belum ada`;
  return "Semua komponen siap";
}

/** Galat dari yt-dlp (impor URL): biasanya karena yt-dlp usang terhadap perubahan YouTube. */
export function looksLikeYtdlpFailure(e: unknown): boolean {
  const err = e as Partial<TattaError> | null;
  return err?.kind === "external_tool" && /yt-dlp/i.test(err.message ?? "");
}
