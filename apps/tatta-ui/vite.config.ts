import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

// Port tetap agar cocok dengan `devUrl` di tauri.conf.json.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: { target: "es2022", outDir: "dist" },
  test: { environment: "node", include: ["src/**/*.test.ts"] },
});
