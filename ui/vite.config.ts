import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import { fileURLToPath } from "node:url";
import { serviceWorker } from "./sw/plugin";

export default defineConfig({
  plugins: [
    react(),
    serviceWorker(fileURLToPath(new URL("./sw/sw.js", import.meta.url))),
  ],
  server: {
    port: 5173,
    proxy: {
      "/api": "http://127.0.0.1:8787",
      "/mcp": "http://127.0.0.1:8787",
      "/apps": "http://127.0.0.1:8787",
    },
  },
  test: {
    environment: "jsdom",
    setupFiles: "./src/test/setup.ts",
    exclude: ["**/node_modules/**", "**/dist/**", "e2e/**"],
    css: { include: [/styles\.css/] },
  },
  build: {
    outDir: "../crates/workbench-server/static",
    emptyOutDir: true,
  },
});
