import { describe, expect, it } from "vitest";
import { buildRequest, defaultForm, fileName, formatClock, toolBlocker, validateForm, type JobForm } from "./form";
import type { ToolsStatus } from "../../transport";

const withFile: JobForm = { ...defaultForm, path: "/v/a.mp4" };

describe("validateForm", () => {
  it("requires a source", () => {
    expect(validateForm(defaultForm)).toMatch(/file video/);
    expect(validateForm(withFile)).toBeNull();
    expect(validateForm({ ...defaultForm, sourceKind: "url", url: "" })).toMatch(/URL/);
    expect(validateForm({ ...defaultForm, sourceKind: "url", url: "https://evil.com/watch?v=a" })).toMatch(/URL/);
    expect(validateForm({ ...defaultForm, sourceKind: "url", url: "http://youtu.be/a" })).toMatch(/URL/);
    expect(validateForm({ ...defaultForm, sourceKind: "url", url: "https://youtu.be/abc" })).toBeNull();
    expect(validateForm({ ...defaultForm, sourceKind: "url", url: "https://www.youtube.com/watch?v=abc" })).toBeNull();
  });
  it("mirrors the backend limits", () => {
    expect(validateForm({ ...withFile, clipCount: 0 })).toMatch(/1–10/);
    expect(validateForm({ ...withFile, clipCount: 11 })).toMatch(/1–10/);
    expect(validateForm({ ...withFile, clipCount: 2.5 })).toMatch(/1–10/);
    expect(validateForm({ ...withFile, minClipSecs: 90 })).toMatch(/Durasi/);
    expect(validateForm({ ...withFile, minClipSecs: 0 })).toMatch(/Durasi/);
    expect(validateForm({ ...withFile, maxClipSecs: 601 })).toMatch(/Durasi/);
    expect(validateForm({ ...withFile, instructions: "x".repeat(1001) })).toMatch(/1000/);
    expect(validateForm({ ...withFile, instructions: "x".repeat(1000) })).toBeNull();
  });
});

describe("buildRequest", () => {
  it("maps the form to the transport contract", () => {
    expect(
      buildRequest({ ...withFile, language: "id", instructions: "  fokus lucu ", subtitleStyle: "boxed" }),
    ).toEqual({
      source: { kind: "file", path: "/v/a.mp4" },
      clipCount: 3,
      minClipSecs: 20,
      maxClipSecs: 90,
      language: "id",
      instructions: "fokus lucu",
      subtitleStyle: "boxed",
      resumeProject: null,
    });
  });
  it("uses null for auto language, blank instructions, and trims the URL", () => {
    const r = buildRequest({ ...defaultForm, sourceKind: "url", url: " https://youtu.be/a ", instructions: "  " });
    expect(r.language).toBeNull();
    expect(r.instructions).toBeNull();
    expect(r.source).toEqual({ kind: "url", url: "https://youtu.be/a" });
  });
});

describe("formatters", () => {
  it("formats clock times and file names", () => {
    expect(formatClock(0)).toBe("0:00");
    expect(formatClock(83_000)).toBe("1:23");
    expect(formatClock(3_599_400)).toBe("59:59");
    expect(formatClock(3_599_600)).toBe("60:00");
    expect(formatClock(-5)).toBe("0:00");
    expect(fileName("/home/u/Video/ep 12.mp4")).toBe("ep 12.mp4");
    expect(fileName("C:\\Users\\u\\a.mkv")).toBe("a.mkv");
  });
});

describe("toolBlocker", () => {
  const ok: ToolsStatus = { ffmpeg: true, ffprobe: true, whisperBinary: false, whisperModel: false, ytdlp: false };
  it("never blocks before the tool status is known", () => {
    expect(toolBlocker("url", null)).toBeNull();
  });
  it("requires ffmpeg and ffprobe for every source", () => {
    expect(toolBlocker("file", { ...ok, ffmpeg: false })).toMatch(/FFmpeg/);
    expect(toolBlocker("file", { ...ok, ffprobe: false })).toMatch(/FFmpeg/);
    expect(toolBlocker("file", ok)).toBeNull();
  });
  it("requires yt-dlp only for URL sources", () => {
    expect(toolBlocker("url", ok)).toMatch(/yt-dlp/);
    expect(toolBlocker("url", ok)).toMatch(/setup-models\.sh ytdlp/);
    expect(toolBlocker("url", { ...ok, ytdlp: true })).toBeNull();
    expect(toolBlocker("file", ok)).toBeNull();
  });
  it("does not block when only whisper is missing", () => {
    expect(toolBlocker("file", { ...ok, whisperBinary: false, whisperModel: false })).toBeNull();
  });
});
