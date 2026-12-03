import { describe, expect, it } from "vitest";
import type { ClipView } from "../../transport";
import {
  approvalSummary,
  changedLines,
  draftProblem,
  formatSeconds,
  initialDraft,
  isDirty,
  nudgeBound,
  setLineText,
  toRequest,
} from "./draft";

const clip: ClipView = {
  id: "clip-01",
  title: "T",
  reason: "R",
  score: 0.9,
  originalStartMs: 10_000,
  originalEndMs: 40_000,
  startMs: 10_000,
  endMs: 40_000,
  outputPath: "/p/01.mp4",
  approved: null,
  edited: false,
  lines: [
    { index: 0, startMs: 10_000, endMs: 12_000, text: "Halo semua" },
    { index: 1, startMs: 12_000, endMs: 14_000, text: "selamat datang" },
  ],
};
const SRC = 100_000;

describe("nudgeBound", () => {
  it("moves the start and end by the delta", () => {
    const d = initialDraft(clip);
    expect(nudgeBound(d, "start", -1000, SRC).startMs).toBe(9_000);
    expect(nudgeBound(d, "end", 100, SRC).endMs).toBe(40_100);
  });
  it("clamps to the source and to a 1 second minimum length", () => {
    const d = initialDraft(clip);
    expect(nudgeBound({ ...d, startMs: 500 }, "start", -1000, SRC).startMs).toBe(0);
    expect(nudgeBound({ ...d, endMs: 99_900 }, "end", 1000, SRC).endMs).toBe(100_000);
    expect(nudgeBound(d, "start", 60_000, SRC).startMs).toBe(39_000);
    expect(nudgeBound(d, "end", -60_000, SRC).endMs).toBe(11_000);
  });
  it("never exceeds the 10 minute maximum length", () => {
    const d = { ...initialDraft(clip), startMs: 0, endMs: 590_000 };
    expect(nudgeBound(d, "end", 60_000, 2_000_000).endMs).toBe(600_000);
    expect(nudgeBound({ ...d, startMs: 100_000, endMs: 690_000 }, "start", -60_000, 2_000_000).startMs).toBe(90_000);
  });
  it("does not mutate the draft", () => {
    const d = initialDraft(clip);
    nudgeBound(d, "start", -1000, SRC);
    expect(d.startMs).toBe(10_000);
  });
});

describe("dirty tracking and request", () => {
  it("a fresh draft is clean", () => {
    expect(isDirty(clip, initialDraft(clip))).toBe(false);
  });
  it("bounds or real text changes make it dirty", () => {
    expect(isDirty(clip, nudgeBound(initialDraft(clip), "end", 100, SRC))).toBe(true);
    expect(isDirty(clip, setLineText(initialDraft(clip), 0, "Hello semua"))).toBe(true);
  });
  it("whitespace-only edits and reverting a change are not dirty", () => {
    expect(isDirty(clip, setLineText(initialDraft(clip), 0, "  Halo   semua "))).toBe(false);
    const there = setLineText(initialDraft(clip), 1, "x");
    expect(isDirty(clip, setLineText(there, 1, "selamat datang"))).toBe(false);
  });
  it("sends only the lines that changed, trimmed", () => {
    let d = setLineText(initialDraft(clip), 0, " Hello semua ");
    d = setLineText(d, 1, "selamat  datang");
    expect(changedLines(clip, d)).toEqual([{ index: 0, text: "Hello semua" }]);
    expect(toRequest(clip, nudgeBound(d, "end", -1000, SRC))).toEqual({
      startMs: 10_000,
      endMs: 39_000,
      lines: [{ index: 0, text: "Hello semua" }],
    });
  });
});

describe("draftProblem / formatting / summary", () => {
  it("flags out-of-range drafts", () => {
    expect(draftProblem(initialDraft(clip), SRC)).toBeNull();
    expect(draftProblem({ ...initialDraft(clip), endMs: 200_000 }, SRC)).toMatch(/durasi video/);
    expect(draftProblem({ ...initialDraft(clip), startMs: 39_500 }, SRC)).toMatch(/1 detik/);
    expect(draftProblem({ ...initialDraft(clip), startMs: -1 }, SRC)).toMatch(/durasi video/);
  });
  it("formats seconds with one decimal", () => {
    expect(formatSeconds(0)).toBe("0:00.0");
    expect(formatSeconds(65_300)).toBe("1:05.3");
    expect(formatSeconds(3_599_950)).toBe("60:00.0");
    expect(formatSeconds(-10)).toBe("0:00.0");
  });
  it("summarizes decisions", () => {
    expect(approvalSummary([{ approved: true }, { approved: false }, { approved: null }, { approved: true }])).toEqual({
      approved: 2,
      rejected: 1,
      pending: 1,
    });
    expect(approvalSummary([])).toEqual({ approved: 0, rejected: 0, pending: 0 });
  });
});
