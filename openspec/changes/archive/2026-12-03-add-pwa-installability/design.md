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

`ui/sw/sw.js` is a plain template. A small Vite plugin (`ui/sw/plugin.ts`,
build only) runs in `closeBundle`, after Vite has written every file,
including those copied from `public/`. It hashes each output file's path and
contents into a build ID and lists the emitted `assets/*` files. It then
writes `sw.js` to the output root with `__BUILD_ID__` and `__PRECACHE__`
filled in. Any change to any built byte (code, CSS, HTML, manifest or icon)
changes the worker's bytes. Browsers then install the new worker. Workbox
would also work, but it adds a dependency and generated code for about 80
lines of fetch handling.

The UI registers the worker only in production builds
(`import.meta.env.PROD`) and passes `updateViaCache: "none"`, so update checks
never come from the HTTP cache. This keeps the Vite dev server and the
Playwright smoke test free of caching.

### Cache busting

There are two layers, and both are keyed to content:

1. **HTTP cache (server headers).**

   | Path | `Cache-Control` |
   | --- | --- |
   | `/assets/*` (content-hashed names) | `private, max-age=31536000, immutable` |
   | `/`, client routes, `/manifest.webmanifest`, `/icons/*`, `/sw.js` | `no-cache` |

   `private` keeps shared proxies from storing auth-protected assets. Files
   with stable names always revalidate. `404` responses carry no caching
   header.
2. **Worker cache.** The cache is named `workbench-<build ID>`. `install`
   caches this build's asset list and the shell, then calls `skipWaiting`.
   `activate` deletes every other `workbench-*` cache and claims open clients.
   A new deploy therefore drops all assets and the shell from the old build
   at once. Stale files never mix across builds.

The worker caches only `/assets/*` and the shell. The manifest and icons stay
network-only. The OS already holds the installed icon, and their names are not
content-hashed.

### Best-effort precache

`/` and `/assets/*` are behind auth. During `install` the worker fetches each
file on its own list and the shell `/` with same-origin credentials. It keeps
only `200`, non-redirected responses, and the shell must also be HTML. A
failed fetch, such as an expired session, does not fail the install. The
runtime fill below covers those files later.

| Request | Strategy |
| --- | --- |
| Navigation (`mode: navigate`) to a console route | Network first. Store a `200`, same-origin, non-redirected HTML response as the shell. Offline: serve the stored shell, or else a built-in offline page. |
| `GET /assets/*` | Cache first, ignoring `Vary` (names are content-hashed, and a `Vary: Origin` from a dev server or proxy would otherwise miss module requests). Store a `200` response. |
| Everything else, including `/api/*`, `/auth/*`, `/mcp*`, `/apps/*`, `/webhooks/*`, manifest, icons, and non-GET | Not intercepted. |

Online behavior stays the same. Every navigation reaches the server, so auth
redirects and fresh `index.html` still arrive. The cached shell is used only
when the fetch rejects.

### Logout clears the cache

The shell holds no user data, but a shared machine should not keep the
console after logout. A navigation to `/auth/logout` deletes the worker's
caches and then continues to the network. This is the one `/auth/*` path the
worker looks at, and it never answers that request from the cache.

### Server routes

`web.rs` adds `GET /manifest.webmanifest`, `GET /sw.js` and
`GET /icons/{*path}`. All three read from the embedded `UI_ASSETS` and return
`404` when the file was not built. Cache headers follow the table above, so
`/` and `/assets/*` gain headers too. `content_type` learns `webmanifest`.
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
