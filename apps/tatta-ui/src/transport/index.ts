import { isTauri } from "@tauri-apps/api/core";
import { createMockTransport } from "./mock";
import { createTauriTransport } from "./tauri";
import type { TattaTransport } from "./types";

export * from "./errors";
export * from "./types";

/** Di dalam aplikasi desktop memakai Tauri IPC; di browser biasa (dev/tes) memakai mock. */
export const transport: TattaTransport = isTauri()
  ? createTauriTransport()
  : createMockTransport({
      // `?setup=blocked` meniru mesin tanpa ffmpeg untuk memeriksa layar Persiapan di browser.
      setup: new URLSearchParams(globalThis.location?.search ?? "").get("setup") === "blocked" ? "blocked" : "ok",
    });
