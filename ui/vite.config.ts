import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

export default defineConfig({
  plugins: [react()],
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
  },
  build: {
    outDir: "../crates/workbench-server/static",
    emptyOutDir: true,
    rolldownOptions: {
      output: {
        advancedChunks: {
          maxSize: 480000,
          groups: [
            {
              name: "markdown",
              test: /react-markdown|remark|rehype|unified|mdast|micromark/,
            },
            {
              name: "react",
              test: /node_modules\/(react|react-dom|scheduler)\//,
            },
            { name: "assistant-ui", test: /@assistant-ui/ },
            { name: "vendor", test: /node_modules/ },
          ],
        },
      },
    },
  },
});
