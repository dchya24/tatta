import { describe, expect, it } from "vitest";
import type { CheckItem, SystemCheck } from "../../transport";
import { blockingItems, looksLikeYtdlpFailure, optionalGaps, summaryText } from "./check";

const item = (id: string, ok: boolean, required: boolean): CheckItem => ({ id, label: id, ok, required, impact: "x", version: null });
const mk = (items: CheckItem[]): SystemCheck => ({
  items,
  ready: items.every((i) => i.ok || !i.required),
  installCommand: null,
});

describe("system check helpers", () => {
  it("splits blocking and optional gaps", () => {
    const c = mk([item("ffmpeg", false, true), item("libass", false, false), item("keychain", true, true)]);
    expect(blockingItems(c).map((i) => i.id)).toEqual(["ffmpeg"]);
    expect(optionalGaps(c).map((i) => i.id)).toEqual(["libass"]);
  });

  it("summarizes by severity", () => {
    expect(summaryText(mk([item("a", false, true), item("b", false, true)]))).toBe("2 syarat wajib belum terpenuhi");
    expect(summaryText(mk([item("a", true, true), item("b", false, false)]))).toBe(
      "Siap dipakai; 1 komponen opsional belum ada",
    );
    expect(summaryText(mk([item("a", true, true)]))).toBe("Semua komponen siap");
  });

  it("recognizes yt-dlp failures so the UI can suggest updating it", () => {
    expect(looksLikeYtdlpFailure({ kind: "external_tool", message: "yt-dlp gagal: ERROR: Unable to extract" })).toBe(true);
    expect(looksLikeYtdlpFailure({ kind: "external_tool", message: "ffmpeg gagal: x" })).toBe(false);
    expect(looksLikeYtdlpFailure({ kind: "ai", message: "yt-dlp" })).toBe(false);
    expect(looksLikeYtdlpFailure({ kind: "external_tool" })).toBe(false);
  });
});
