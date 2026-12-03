import { describe, expect, it } from "vitest";
import type { JobEvent, StageName } from "../../transport";
import {
  initialJobState,
  jobReducer,
  overallPercent,
  resumeRequest,
  stageFraction,
  stageStatus,
  type JobState,
} from "./jobState";

const progress = (stage: StageName, percent: number, message = "", jobId = "proj-1"): JobEvent => ({
  type: "progress",
  jobId,
  stage,
  percent,
  message,
  clipId: null,
});

describe("stageFraction", () => {
  it("passes percent through for normal stages and clamps", () => {
    expect(stageFraction("transcribe", 42, "transkripsi")).toBe(42);
    expect(stageFraction("transcribe", 140, "")).toBe(100);
    expect(stageFraction("transcribe", -5, "")).toBe(0);
  });
  it("combines per-clip progress for reframe and render", () => {
    expect(stageFraction("render", 50, "merender 1/3: Judul")).toBeCloseTo(16.67, 1);
    expect(stageFraction("render", 0, "merender 2/3: X")).toBeCloseTo(33.33, 1);
    expect(stageFraction("render", 100, "merender 3/3: X")).toBe(100);
    expect(stageFraction("reframe", 100, "reframe 1/2: A")).toBe(50);
  });
  it("falls back to raw percent when the message has no clip counter", () => {
    expect(stageFraction("render", 60, "klip sudah dirender")).toBe(60);
    expect(stageFraction("render", 60, "merender 0/3: x")).toBe(60);
    expect(stageFraction("render", 60, "merender 5/3: x")).toBe(60);
  });
});

describe("overallPercent / stageStatus", () => {
  it("grows monotonically across stages and never reaches 100", () => {
    expect(overallPercent(null, 0)).toBe(0);
    expect(overallPercent("ingest", 0)).toBe(0);
    expect(overallPercent("prepare", 0)).toBe(5);
    expect(overallPercent("transcribe", 100)).toBe(50); // 5 + 10 + 35
    expect(overallPercent("render", 100)).toBe(99);
    const seq = (["ingest", "prepare", "transcribe", "curate", "refine", "reframe", "render"] as const).map(
      (s) => overallPercent(s, 50),
    );
    expect([...seq].sort((a, b) => a - b)).toEqual(seq);
  });
  it("derives stage status from the current stage", () => {
    expect(stageStatus("prepare", null)).toBe("pending");
    expect(stageStatus("ingest", "curate")).toBe("done");
    expect(stageStatus("curate", "curate")).toBe("active");
    expect(stageStatus("render", "curate")).toBe("pending");
  });
});

describe("jobReducer", () => {
  const run = (...actions: Parameters<typeof jobReducer>[1][]): JobState =>
    actions.reduce(jobReducer, initialJobState);

  it("walks submit → progress → finished", () => {
    const mid = run(
      { type: "submit" },
      { type: "started", projectId: "proj-1" },
      { type: "event", event: progress("transcribe", 30, "transkripsi (whisper.cpp)") },
    );
    expect(mid).toMatchObject({ phase: "running", projectId: "proj-1", stage: "transcribe", fraction: 30 });
    const done = jobReducer(mid, {
      type: "event",
      event: { type: "finished", projectId: "proj-1", outputs: ["/a.mp4"], candidates: [] },
    });
    expect(done).toMatchObject({ phase: "finished", outputs: ["/a.mp4"] });
  });

  it("learns the project id from the first progress event if 'started' lags", () => {
    const s = run({ type: "submit" }, { type: "event", event: progress("ingest", 1, "x", "proj-9") });
    expect(s).toMatchObject({ phase: "running", projectId: "proj-9" });
  });

  it("keeps the project id on failure so the job can be resumed", () => {
    const s = run(
      { type: "submit" },
      { type: "started", projectId: "proj-1" },
      { type: "event", event: { type: "failed", error: { kind: "ai", message: "503" } } },
    );
    expect(s).toEqual({ phase: "failed", projectId: "proj-1", error: { kind: "ai", message: "503" } });
  });

  it("ignores late progress after cancellation", () => {
    const s = run(
      { type: "submit" },
      { type: "started", projectId: "proj-1" },
      { type: "cancelling" },
      { type: "event", event: { type: "cancelled" } },
      { type: "event", event: progress("render", 10, "merender 1/1: x") },
    );
    expect(s).toEqual({ phase: "cancelled", projectId: "proj-1" });
  });

  it("marks cancelling only while running and resets to idle", () => {
    expect(jobReducer(initialJobState, { type: "cancelling" })).toBe(initialJobState);
    expect(run({ type: "submit" }, { type: "cancelling" })).toMatchObject({ cancelling: true });
    expect(run({ type: "submit" }, { type: "reset" })).toBe(initialJobState);
  });

  it("a rejected start (validation) becomes a failure without a project", () => {
    const s = run({ type: "submit" }, { type: "rejected", error: { kind: "invalid_input", message: "x" } });
    expect(s).toMatchObject({ phase: "failed", projectId: null });
  });
});

describe("resumeRequest", () => {
  it("reuses the last request but targets the same project", () => {
    const last = {
      source: { kind: "url", url: "https://youtu.be/a" },
      clipCount: 3,
      minClipSecs: 20,
      maxClipSecs: 90,
      language: null,
      instructions: null,
      subtitleStyle: "classic",
      resumeProject: null,
    } as const;
    expect(resumeRequest(last, "proj-7")).toEqual({ ...last, resumeProject: "proj-7" });
    expect(last.resumeProject).toBeNull();
  });
});
