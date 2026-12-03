// Template: sw/plugin.ts stamps the build id and precache list at build time.
const PREFIX = "workbench-";
const CACHE = PREFIX + "__BUILD_ID__";
const PRECACHE = __PRECACHE__;
const SHELL = "/";
const OFFLINE_PAGE = `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>workbench</title>
<style>
body { margin: 0; min-height: 100vh; display: grid; place-items: center;
  background: #0d1117; color: #e6edf3; font-family: ui-sans-serif, system-ui, sans-serif; }
main { max-width: 28rem; padding: 2rem; }
p { color: #8b949e; line-height: 1.6; }
</style>
</head>
<body><main><h1>workbench is offline</h1>
<p>The console could not reach the server. It opens again once the connection returns.</p>
</main></body>
</html>`;

const isConsoleRoute = (path) => path === "/" || path.startsWith("/projects/");

// Login redirects and errors must never be stored.
const cacheable = (response) =>
  response.ok && !response.redirected && response.type === "basic";

const isHtml = (response) =>
  (response.headers.get("content-type") || "").startsWith("text/html");

self.addEventListener("install", (event) => {
  event.waitUntil(precache().then(() => self.skipWaiting()));
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      const names = await caches.keys();
      await Promise.all(
        names
          .filter((name) => name.startsWith(PREFIX) && name !== CACHE)
          .map((name) => caches.delete(name)),
      );
      await self.clients.claim();
    })(),
  );
});

self.addEventListener("fetch", (event) => {
  const { request } = event;
  if (request.method !== "GET") return;
  const url = new URL(request.url);
  if (url.origin !== self.location.origin) return;

  if (request.mode === "navigate") {
    if (url.pathname === "/auth/logout") {
      event.respondWith(clearCaches().then(() => fetch(request)));
    } else if (isConsoleRoute(url.pathname)) {
      event.respondWith(networkFirst(event));
    }
    return;
  }
  if (url.pathname.startsWith("/assets/")) {
    event.respondWith(cacheFirst(event));
  }
});

// Best effort: an expired session must not fail the install.
async function precache() {
  const cache = await caches.open(CACHE);
  await Promise.all(
    [SHELL, ...PRECACHE].map(async (url) => {
      try {
        const response = await fetch(url, {
          credentials: "same-origin",
          redirect: "manual",
          cache: "no-cache",
        });
        if (cacheable(response) && (url !== SHELL || isHtml(response))) {
          await cache.put(url, response);
        }
      } catch {
        // Filled at runtime instead.
      }
    }),
  );
}

async function networkFirst(event) {
  const cache = await caches.open(CACHE);
  try {
    const response = await fetch(event.request);
    if (cacheable(response) && isHtml(response)) {
      event.waitUntil(cache.put(SHELL, response.clone()));
    }
    return response;
  } catch {
    const shell = await cache.match(SHELL);
    return (
      shell ||
      new Response(OFFLINE_PAGE, {
        status: 503,
        headers: { "content-type": "text/html; charset=utf-8" },
      })
    );
  }
}

async function cacheFirst(event) {
  const cache = await caches.open(CACHE);
  const hit = await cache.match(event.request);
  if (hit) return hit;
  const response = await fetch(event.request);
  if (cacheable(response)) {
    event.waitUntil(cache.put(event.request, response.clone()));
  }
  return response;
}

async function clearCaches() {
  const names = await caches.keys();
  await Promise.all(
    names.filter((name) => name.startsWith(PREFIX)).map((name) => caches.delete(name)),
  );
}
