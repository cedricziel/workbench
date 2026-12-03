import { createHash } from "node:crypto";
import { readdir, readFile, stat, writeFile } from "node:fs/promises";
import path from "node:path";
import type { Plugin } from "vite";

export type BuiltFile = { path: string; contents: Uint8Array };

const WORKER = "sw.js";
/** Loaded only when the server enables browser telemetry; precaching it would download it for everyone. */
const OPTIONAL_CHUNK = "assets/telemetry-sdk-";

/** Stamps the worker with a hash of every built file so any byte change ships a new worker and cache. */
export function renderServiceWorker(
  template: string,
  files: BuiltFile[],
): string {
  const built = files
    .filter((file) => file.path !== WORKER)
    .sort((a, b) => (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
  const hash = createHash("sha256");
  for (const file of built) {
    hash.update(`${file.path}\0${file.contents.length}\0`);
    hash.update(file.contents);
  }
  const buildId = hash.digest("hex").slice(0, 16);
  const precache = built
    .filter(
      (file) =>
        file.path.startsWith("assets/") &&
        !file.path.startsWith(OPTIONAL_CHUNK),
    )
    .map((file) => `/${file.path}`);
  return template
    .replaceAll("__BUILD_ID__", buildId)
    .replaceAll("__PRECACHE__", JSON.stringify(precache));
}

/** Writes `sw.js` after Vite has emitted the bundle and copied `public/`. */
export function serviceWorker(templatePath: string): Plugin {
  let outDir = "";
  return {
    name: "workbench-service-worker",
    apply: "build",
    configResolved(config) {
      outDir = path.resolve(config.root, config.build.outDir);
    },
    async closeBundle() {
      const template = await readFile(templatePath, "utf8");
      const files = await collect(outDir);
      await writeFile(
        path.join(outDir, WORKER),
        renderServiceWorker(template, files),
      );
    },
  };
}

async function collect(root: string): Promise<BuiltFile[]> {
  const paths = await readdir(root, { recursive: true });
  const files = await Promise.all(
    paths.map(async (relative) => {
      const full = path.join(root, relative);
      return (await stat(full)).isFile()
        ? [{ path: relative.split(path.sep).join("/"), contents: await readFile(full) }]
        : [];
    }),
  );
  return files.flat();
}
