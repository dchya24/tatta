import { describe, expect, it } from "vitest";
import { createMockTransport } from "./mock";
import type { JobEvent, TattaTransport } from "./types";

/** Menjalankan job tiruan sampai selesai dan mengembalikan id proyeknya. */
async function finishedProject(t: TattaTransport): Promise<string> {
  await t.saveApiKey("ok");
  return await new Promise<string>((resolve, reject) => {
    t.startJob(
      {
        source: { kind: "file", path: "/v/a.mp4" },
        clipCount: 3,
        minClipSecs: 20,
        maxClipSecs: 90,
        language: null,
        instructions: null,
        subtitleStyle: "classic",
        resumeProject: null,
      },
      (e: JobEvent) => {
        if (e.type === "finished") resolve(e.projectId);
        if (e.type === "failed") reject(new Error("job gagal"));
      },
    ).catch(reject);
  });
}

const fresh = () => createMockTransport({ latencyMs: 0, stepMs: 0 });

describe("mock review", () => {
  it("opens a finished project and rejects unknown ones", async () => {
    const t = fresh();
    const id = await finishedProject(t);
    const p = await t.openProject(id);
    expect(p.clips).toHaveLength(3);
    expect(p.hasTranscript).toBe(true);
    expect(p.clips[0]).toMatchObject({ approved: null, edited: false });
    expect(p.clips[0]?.lines.length).toBeGreaterThan(0);
    await expect(t.openProject("proj-0")).rejects.toMatchObject({ kind: "invalid_input" });
  });

  it("persists approval decisions and returns copies", async () => {
    const t = fresh();
    const id = await finishedProject(t);
    await t.setClipApproval(id, "clip-01", true);
    await t.setClipApproval(id, "clip-02", false);
    const p = await t.openProject(id);
    expect([p.clips[0]?.approved, p.clips[1]?.approved, p.clips[2]?.approved]).toEqual([true, false, null]);
    p.clips[0]!.approved = null; // mengubah salinan tidak memengaruhi penyimpanan
    expect((await t.openProject(id)).clips[0]?.approved).toBe(true);
    await t.setClipApproval(id, "clip-01", null);
    expect((await t.openProject(id)).clips[0]?.approved).toBeNull();
    await expect(t.setClipApproval(id, "clip-99", true)).rejects.toMatchObject({ kind: "invalid_input" });
  });

  it("rerender applies trim and text edits and reports progress", async () => {
    const t = fresh();
    const id = await finishedProject(t);
    const before = (await t.openProject(id)).clips[0]!;
    const events: JobEvent[] = [];
    const after = await t.rerenderClip(
      id,
      "clip-01",
      { startMs: before.startMs + 1000, endMs: before.endMs - 2000, lines: [{ index: 1, text: "baris baru" }] },
      (e) => events.push(e),
    );
    expect(after.startMs).toBe(before.startMs + 1000);
    expect(after.endMs).toBe(before.endMs - 2000);
    expect(after.edited).toBe(true);
    expect(after.lines[1]?.text).toBe("baris baru");
    expect(after.lines[0]?.text).toBe(before.lines[0]?.text);
    expect(events.filter((e) => e.type === "progress").length).toBeGreaterThan(0);
    // Pembukaan ulang melihat hasil yang sama; batas asli tetap tersedia.
    const reopened = (await t.openProject(id)).clips[0]!;
    expect(reopened.startMs).toBe(after.startMs);
    expect(reopened.originalStartMs).toBe(before.originalStartMs);
  });

  it("rerender validates bounds and line indices like the backend", async () => {
    const t = fresh();
    const id = await finishedProject(t);
    const clip = (await t.openProject(id)).clips[0]!;
    const run = (startMs: number, endMs: number, lines: { index: number; text: string }[] = []) =>
      t.rerenderClip(id, "clip-01", { startMs, endMs, lines }, () => {});
    await expect(run(5000, 5000)).rejects.toMatchObject({ kind: "invalid_input" });
    await expect(run(5000, 4000)).rejects.toMatchObject({ kind: "invalid_input" });
    await expect(run(0, 500)).rejects.toMatchObject({ kind: "invalid_input" });
    await expect(run(0, 700_000)).rejects.toMatchObject({ kind: "invalid_input" });
    await expect(run(0, 9_999_999)).rejects.toMatchObject({ kind: "invalid_input" });
    await expect(run(clip.startMs, clip.endMs, [{ index: 99, text: "x" }])).rejects.toMatchObject({
      kind: "invalid_input",
    });
    // Penolakan tidak mengubah apa pun.
    expect((await t.openProject(id)).clips[0]?.edited).toBe(false);
  });

  it("has no preview URL in mock mode", () => {
    expect(fresh().mediaUrl("/x.mp4", 3)).toBe("");
  });

  it("exports only approved clips and refuses when none are approved", async () => {
    const t = fresh();
    const id = await finishedProject(t);
    await expect(t.exportApproved(id)).rejects.toMatchObject({ kind: "invalid_input" });
    const p = await t.openProject(id);
    await t.setClipApproval(id, p.clips[1]!.id, true);
    const r = await t.exportApproved(id);
    expect(r?.files).toHaveLength(1);
    expect(r?.files[0]).toContain("02_");
  });

  it("lists finished projects newest first with approval counts", async () => {
    const t = fresh();
    expect(await t.listProjects()).toEqual([]);
    const a = await finishedProject(t);
    const b = await finishedProject(t);
    const p = await t.openProject(a);
    await t.setClipApproval(a, p.clips[0]!.id, true);
    const list = await t.listProjects();
    expect(list.map((x) => x.projectId)).toEqual([b, a]);
    expect(list[1]).toMatchObject({ clipCount: 3, approvedCount: 1, ready: true });
  });
});
