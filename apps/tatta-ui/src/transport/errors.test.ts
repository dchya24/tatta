import { describe, expect, it } from "vitest";
import { describeError, toTattaError } from "./errors";
import { createMockTransport } from "./mock";

describe("describeError", () => {
  it("formats TattaError from Rust", () => {
    expect(describeError({ kind: "ai", message: "API key ditolak" })).toBe("Provider AI: API key ditolak");
    expect(describeError({ kind: "cancelled" })).toBe("Dibatalkan");
    expect(describeError({ kind: "baru", message: "x" })).toBe("baru: x");
  });
  it("handles Error, string and unknown", () => {
    expect(describeError(new Error("boom"))).toBe("boom");
    expect(describeError("teks")).toBe("teks");
    expect(describeError(42)).toMatch(/tidak diketahui/);
    expect(describeError(null)).toMatch(/tidak diketahui/);
  });
});

describe("toTattaError", () => {
  it("keeps TattaError and wraps everything else", () => {
    const e = { kind: "ai", message: "x" } as const;
    expect(toTattaError(e)).toBe(e);
    expect(toTattaError(new Error("boom"))).toEqual({ kind: "io", message: "boom" });
    expect(toTattaError("teks")).toEqual({ kind: "io", message: "teks" });
  });
});

describe("mock transport", () => {
  it("never exposes the key and validates input", async () => {
    const t = createMockTransport(0);
    expect(await t.settingsStatus()).toEqual({ hasKey: false, model: "gemini-3.5-flash-lite" });
    await expect(t.saveApiKey("  ")).rejects.toMatchObject({ kind: "invalid_input" });
    await t.saveApiKey(" rahasia ");
    const status = await t.settingsStatus();
    expect(status.hasKey).toBe(true);
    expect(JSON.stringify(status)).not.toContain("rahasia");
    await t.clearApiKey();
    expect((await t.settingsStatus()).hasKey).toBe(false);
  });
  it("reports connection problems with typed errors", async () => {
    const t = createMockTransport(0);
    await expect(t.testConnection("gemini-3.5-flash")).rejects.toMatchObject({ kind: "invalid_input" });
    await t.saveApiKey("bad");
    await expect(t.testConnection("gemini-3.5-flash")).rejects.toMatchObject({ kind: "ai" });
    await t.saveApiKey("ok");
    await expect(t.testConnection("gemini-9")).rejects.toMatchObject({ kind: "ai" });
    expect((await t.testConnection("gemini-3.5-flash")).model).toBe("gemini-3.5-flash");
    expect((await t.listModels()).length).toBeGreaterThan(0);
  });
});
