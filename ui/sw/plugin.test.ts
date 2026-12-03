// @vitest-environment node
import { describe, expect, it } from "vitest";
import { renderServiceWorker, type BuiltFile } from "./plugin";

const template = 'const ID = "__BUILD_ID__"; const LIST = __PRECACHE__;';
const file = (path: string, text: string): BuiltFile => ({
  path,
  contents: new TextEncoder().encode(text),
});

const buildId = (worker: string) => /ID = "([0-9a-f]+)"/.exec(worker)?.[1];

describe("renderServiceWorker", () => {
  const build = [
    file("index.html", "<html>"),
    file("assets/index-abc.js", "code"),
    file("icons/icon-192.png", "png"),
    file("manifest.webmanifest", "{}"),
  ];

  it("changes the build id when content changes under the same name", () => {
    const before = renderServiceWorker(template, build);
    const after = renderServiceWorker(template, [
      ...build.slice(0, 2),
      file("icons/icon-192.png", "new png"),
      build[3],
    ]);
    expect(buildId(before)).toMatch(/^[0-9a-f]{16}$/);
    expect(buildId(after)).not.toBe(buildId(before));
  });

  it("is stable for the same files in any order and ignores an old worker", () => {
    const a = renderServiceWorker(template, build);
    const b = renderServiceWorker(template, [
      ...[...build].reverse(),
      file("sw.js", "previous worker"),
    ]);
    expect(b).toBe(a);
  });

  it("leaves the optional telemetry chunk out of the precache", () => {
    const worker = renderServiceWorker(template, [
      ...build,
      file("assets/telemetry-sdk-xyz.js", "sdk"),
    ]);
    expect(worker).toContain('LIST = ["/assets/index-abc.js"]');
  });

  it("precaches only hashed assets", () => {
    const worker = renderServiceWorker(template, build);
    expect(worker).toContain('LIST = ["/assets/index-abc.js"]');
  });
});
