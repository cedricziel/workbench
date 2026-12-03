// @vitest-environment node
import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it } from "vitest";
import { renderServiceWorker } from "./plugin";

const ORIGIN = "https://wb.test";
const template = readFileSync(new URL("./sw.js", import.meta.url), "utf8");

type Handler = (event: FakeEvent) => void;
type FakeEvent = {
  request: Request & { mode?: string };
  respondWith: (response: Promise<Response>) => void;
  waitUntil: (work: Promise<unknown>) => void;
};

function serverResponse(
  body: string,
  init: ResponseInit & { type?: string; redirected?: boolean } = {},
) {
  const response = new Response(body, init);
  Object.defineProperty(response, "type", { value: init.type ?? "basic" });
  Object.defineProperty(response, "redirected", {
    value: init.redirected ?? false,
  });
  return response;
}

const html = (body: string) =>
  serverResponse(body, { headers: { "content-type": "text/html" } });
const loginRedirect = () => {
  const response = serverResponse("", { type: "opaqueredirect" });
  Object.defineProperty(response, "ok", { value: false });
  return response;
};

class FakeCaches {
  stores = new Map<string, Map<string, Response>>();
  async open(name: string) {
    let store = this.stores.get(name);
    if (!store) {
      store = new Map();
      this.stores.set(name, store);
    }
    const key = (input: string | Request) =>
      new URL(typeof input === "string" ? input : input.url, ORIGIN).href;
    return {
      put: async (input: string | Request, response: Response) => {
        store.set(key(input), response);
      },
      match: async (
        input: string | Request,
        options: { ignoreVary?: boolean } = {},
      ) => {
        const hit = store.get(key(input));
        const varies = hit?.headers.get("vary") && typeof input !== "string";
        if (!hit || (varies && !options.ignoreVary)) return undefined;
        // Real caches keep the response type; clone() on a fake would not.
        const copy = hit.clone();
        Object.defineProperty(copy, "type", { value: hit.type });
        return copy;
      },
    };
  }
  async match(
    input: string | Request,
    options: { ignoreVary?: boolean; cacheName?: string } = {},
  ) {
    const names = options.cacheName ? [options.cacheName] : [...this.stores.keys()];
    for (const name of names) {
      if (!this.stores.has(name)) continue;
      const hit = await (await this.open(name)).match(input, options);
      if (hit) return hit;
    }
    return undefined;
  }
  async keys() {
    return [...this.stores.keys()];
  }
  async delete(name: string) {
    return this.stores.delete(name);
  }
}

function loadWorker(files: { path: string; text: string }[]) {
  const source = renderServiceWorker(
    template,
    files.map((f) => ({
      path: f.path,
      contents: new TextEncoder().encode(f.text),
    })),
  );
  const cacheName = `workbench-${/PREFIX \+ "([0-9a-f]+)"/.exec(source)?.[1]}`;
  const handlers = new Map<string, Handler>();
  const caches = new FakeCaches();
  const network = new Map<string, () => Response>();
  const fetched: string[] = [];
  let online = true;
  const fetch = async (input: string | Request) => {
    const url = new URL(typeof input === "string" ? input : input.url, ORIGIN)
      .pathname;
    fetched.push(url);
    if (!online) throw new TypeError("network down");
    // Like the server, every console route answers with the shell.
    const reply =
      network.get(url) ??
      (url.startsWith("/projects/") ? network.get("/") : undefined);
    return reply ? reply() : serverResponse("missing", { status: 404 });
  };
  let claimed = false;
  const self = {
    location: new URL(ORIGIN),
    addEventListener: (type: string, handler: Handler) =>
      handlers.set(type, handler),
    skipWaiting: async () => {},
    clients: {
      claim: async () => {
        claimed = true;
      },
    },
  };
  new Function("self", "caches", "fetch", source)(self, caches, fetch);

  async function dispatch(type: string, request?: Request, mode?: string) {
    const pending: Promise<unknown>[] = [];
    let response: Promise<Response> | undefined;
    if (request && mode) Object.defineProperty(request, "mode", { value: mode });
    handlers.get(type)!({
      request: request as FakeEvent["request"],
      respondWith: (r) => (response = r),
      waitUntil: (w) => pending.push(w),
    });
    const result = await response;
    await Promise.all(pending);
    return result;
  }

  return {
    caches,
    cacheName,
    network,
    fetched,
    claimed: () => claimed,
    setOnline: (value: boolean) => (online = value),
    install: () => dispatch("install"),
    activate: () => dispatch("activate"),
    navigate: (path: string) =>
      dispatch("fetch", new Request(ORIGIN + path), "navigate"),
    get: (path: string, init?: RequestInit) =>
      dispatch("fetch", new Request(ORIGIN + path, init), "cors"),
  };
}

const build = [
  { path: "index.html", text: "<html>" },
  { path: "assets/index-abc.js", text: "code" },
];

describe("service worker", () => {
  let sw: ReturnType<typeof loadWorker>;
  beforeEach(() => {
    sw = loadWorker(build);
    sw.network.set("/", () => html("shell v1"));
    sw.network.set("/assets/index-abc.js", () =>
      serverResponse("code", { headers: { vary: "Origin" } }),
    );
  });

  it("precaches the shell and this build's assets on install", async () => {
    await sw.install();
    const store = sw.caches.stores.get(sw.cacheName)!;
    expect([...store.keys()].sort()).toEqual([
      `${ORIGIN}/`,
      `${ORIGIN}/assets/index-abc.js`,
    ]);
  });

  it("installs without storing login redirects", async () => {
    sw.network.set("/", loginRedirect);
    sw.network.set("/assets/index-abc.js", loginRedirect);
    await sw.install();
    expect(sw.caches.stores.get(sw.cacheName)?.size).toBe(0);
  });

  it("reuses unchanged assets from the previous build's cache", async () => {
    const old = await sw.caches.open("workbench-oldbuild");
    await old.put("/assets/index-abc.js", serverResponse("code"));
    sw.fetched.length = 0;
    await sw.install();
    expect(sw.fetched).toEqual(["/"]);
    expect(sw.caches.stores.get(sw.cacheName)?.size).toBe(2);
  });

  it("deletes other builds' caches on activate and claims clients", async () => {
    await sw.caches.open("workbench-oldbuild");
    await sw.caches.open("unrelated");
    await sw.install();
    await sw.activate();
    expect(await sw.caches.keys()).toEqual(["unrelated", sw.cacheName]);
    expect(sw.claimed()).toBe(true);
  });

  it("serves navigations from the network while online", async () => {
    await sw.install();
    sw.network.set("/", () => html("shell v2"));
    const response = await sw.navigate("/projects/x/board");
    expect(await response!.text()).toBe("shell v2");
  });

  it("does not replace the shell with a login redirect", async () => {
    await sw.install();
    sw.network.set("/projects/x/board", loginRedirect);
    const response = await sw.navigate("/projects/x/board");
    expect(response!.type).toBe("opaqueredirect");
    sw.setOnline(false);
    expect(await (await sw.navigate("/"))!.text()).toBe("shell v1");
  });

  it("falls back to the cached shell offline, else an offline page", async () => {
    sw.setOnline(false);
    const empty = await sw.navigate("/");
    expect(empty!.status).toBe(503);
    expect(await empty!.text()).toContain("offline");

    sw.setOnline(true);
    await sw.navigate("/projects/x/chat");
    sw.setOnline(false);
    expect(await (await sw.navigate("/"))!.text()).toBe("shell v1");
  });

  it("serves assets cache first", async () => {
    await sw.install();
    sw.setOnline(false);
    const response = await sw.get("/assets/index-abc.js");
    expect(await response!.text()).toBe("code");
  });

  it("does not intercept API, auth, MCP, apps, metadata or writes", async () => {
    for (const path of [
      "/api/projects",
      "/auth/me",
      "/mcp",
      "/manifest.webmanifest",
      "/icons/icon-192.png",
    ]) {
      expect(await sw.get(path), path).toBeUndefined();
    }
    for (const path of ["/apps/projects/x/", "/api/health", "/openapi.json"]) {
      expect(await sw.navigate(path), path).toBeUndefined();
    }
    expect(
      await sw.get("/assets/index-abc.js", { method: "POST", body: "x" }),
    ).toBeUndefined();
  });

  it("clears caches before a logout navigation reaches the server", async () => {
    await sw.install();
    sw.network.set("/auth/logout", () => html("bye"));
    const response = await sw.navigate("/auth/logout");
    expect(await response!.text()).toBe("bye");
    expect(await sw.caches.keys()).toEqual([]);
  });
});
