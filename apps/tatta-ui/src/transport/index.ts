import { isTauri } from "@tauri-apps/api/core";
import { createMockTransport } from "./mock";
import { createTauriTransport } from "./tauri";
import type { TattaTransport } from "./types";

export * from "./errors";
export * from "./types";

/** Di dalam aplikasi desktop memakai Tauri IPC; di browser biasa (dev/tes) memakai mock. */
export const transport: TattaTransport = isTauri() ? createTauriTransport() : createMockTransport();
