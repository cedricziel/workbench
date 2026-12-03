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
  event.waitUntil(clearCaches(CACHE).then(() => self.clients.claim()));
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

// A Vary header (e.g. Origin from a proxy) must not hide a stored response.
const lookup = (request, cacheName) =>
  caches.match(request, { ignoreVary: true, cacheName });

// Best effort: an expired session must not fail the install.
async function precache() {
  const cache = await caches.open(CACHE);
  await Promise.all([
    store(cache, SHELL, () => fetchFresh(SHELL), isHtml),
    // Hashed names: reuse a copy from the previous build before downloading.
    ...PRECACHE.map((url) =>
      store(cache, url, async () => (await lookup(url)) || fetchFresh(url, "default")),
    ),
  ]);
}

const fetchFresh = (url, cache = "no-cache") =>
  fetch(url, { credentials: "same-origin", redirect: "manual", cache });

async function store(cache, url, load, accept = () => true) {
  try {
    const response = await load();
    if (cacheable(response) && accept(response)) await cache.put(url, response);
  } catch {
    // Filled at runtime instead.
  }
}

async function networkFirst(event) {
  try {
    const response = await fetch(event.request);
    if (cacheable(response) && isHtml(response)) {
      const copy = response.clone();
      event.waitUntil(caches.open(CACHE).then((cache) => cache.put(SHELL, copy)));
    }
    return response;
  } catch {
    return (
      (await lookup(SHELL, CACHE)) ||
      new Response(OFFLINE_PAGE, {
        status: 503,
        headers: { "content-type": "text/html; charset=utf-8" },
      })
    );
  }
}

async function cacheFirst(event) {
  const hit = await lookup(event.request, CACHE);
  if (hit) return hit;
  const response = await fetch(event.request);
  if (cacheable(response)) {
    const copy = response.clone();
    event.waitUntil(caches.open(CACHE).then((cache) => cache.put(event.request, copy)));
  }
  return response;
}

/** Deletes every workbench cache except `keep`. */
async function clearCaches(keep) {
  const names = await caches.keys();
  await Promise.all(
    names
      .filter((name) => name.startsWith(PREFIX) && name !== keep)
      .map((name) => caches.delete(name)),
  );
}
