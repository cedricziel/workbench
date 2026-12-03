# Design

## Context

The console is a Vite/React SPA. `pnpm build` writes it to
`crates/workbench-server/static/`, and `include_dir!` embeds that directory in
the binary. `/` and the client routes return `index.html`. Hashed bundles are
served from `/assets/*`. With OIDC on, `auth::require_auth` protects every
path except an explicit public list. The Rust CI job does not build the UI, so
`static/` there holds only the checked-in placeholder `index.html`.

## Decisions

### Build-stamped service worker without a library

`ui/src/sw.js` is a plain template. A small Vite plugin in `vite.config.ts`
reads it during `generateBundle`, replaces `__BUILD_ID__` with a hash of the
emitted file names, and emits `sw.js` at the output root. A new build changes
the worker's bytes, so browsers install the new worker. The worker's cache
name includes the build ID, and `activate` deletes every other workbench
cache. Workbox would also work, but it adds a dependency and generated code
for about 60 lines of fetch handling.

The UI registers the worker only in production builds
(`import.meta.env.PROD`). This keeps the Vite dev server and the Playwright
smoke test free of caching.

### Runtime caching, no precache

`/` and `/assets/*` are behind auth. A precache list fetched during `install`
would fail or cache a login redirect when the session has expired. The worker
fills its cache from real responses instead:

| Request | Strategy |
| --- | --- |
| Navigation (`mode: navigate`) to a console route | Network first. Store a `200`, same-origin, non-redirected response as the shell. Offline: serve the stored shell, or else a built-in offline page. |
| `GET /assets/*`, `/icons/*`, `/manifest.webmanifest` | Cache first, then store a `200` response. Asset names are content-hashed. |
| `/api/*`, `/auth/*`, `/mcp*`, `/apps/*`, `/webhooks/*`, `/.well-known/*`, `/openapi.json`, non-GET | Not intercepted. |

Online behavior stays the same. Every navigation reaches the server, so auth
redirects and fresh `index.html` still arrive. The cache only acts when the
fetch rejects.

### Logout clears the cache

The shell holds no user data, but a shared machine should not keep the
console after logout. A navigation to `/auth/logout` deletes the worker's
caches and then continues to the network. This is the one `/auth/*` path the
worker looks at, and it never answers that request from the cache.

### Server routes

`web.rs` adds `GET /manifest.webmanifest`, `GET /sw.js` and
`GET /icons/{*path}`. All three read from the embedded `UI_ASSETS` and return
`404` when the file was not built. `sw.js` sends `Cache-Control: no-cache` so
that update checks reach the server. `content_type` learns `webmanifest`.
`auth::is_public` gets the two exact paths and the `/icons/` prefix.

### Icons

One SVG mark in `ui/public/icons/icon.svg`. The PNGs (192, 512, maskable 512
with safe-zone padding, 180 Apple touch icon) are rendered from it once with
`rsvg-convert` and checked in, so the build needs no image tooling.

## Risks / Trade-offs

- **A broken worker stays installed.** Network-first navigation and the
  build-stamped cache limit the damage. A later deploy replaces the worker
  automatically.
- **Rust CI cannot see built files.** Rust tests cover routing, public access
  and headers. A missing file returns `404`, not a login redirect. The UI job
  checks that the built output contains `sw.js` and the manifest.
- **Public metadata.** The manifest and icons reveal that a workbench runs
  at this host. `/mcp/server-card` already does that.
