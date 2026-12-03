# Tasks

## 1. Server

- [ ] 1.1 Add `/manifest.webmanifest`, `/icons/` and `/sw.js` to the public paths in `auth.rs`; verify the `is_public` unit test covers them and that `/assets/x.js` stays protected
- [ ] 1.2 Add `GET /manifest.webmanifest`, `GET /sw.js` and `GET /icons/{*path}` serving embedded UI files, with `application/manifest+json` for `.webmanifest`; verify HTTP tests for `404` on missing files, and the auth test that these paths are not redirected without a session
- [ ] 1.3 Send `Cache-Control: no-cache` on the console HTML, manifest, icons and `sw.js`, and `private, max-age=31536000, immutable` on existing `/assets/*` files only; verify HTTP tests for the shell header and for no caching header on a `404` asset

## 2. UI

- [ ] 2.1 Add the SVG mark, rendered PNG icons and `manifest.webmanifest` under `ui/public/`; link the manifest, theme color and Apple meta tags from `ui/index.html`
- [ ] 2.2 Add the service worker template and the build-only Vite plugin that hashes every built file into the build ID, lists `assets/*` for precache, and writes `sw.js`; verify unit tests that a content-only change alters the ID and that the precache list holds only assets
- [ ] 2.3 Cover the worker in Vitest: best-effort precache that skips redirects, activation deleting other builds' caches, network-first navigation with shell fallback and offline page, cache-first assets, pass-through for everything else, cache deletion on logout navigation
- [ ] 2.4 Register the worker in production builds only, with `updateViaCache: "none"`
- [ ] 2.5 Add the offline banner driven by `online`/`offline` events; verify with a Vitest test

## 3. Verification

- [ ] 3.1 Run fmt, clippy, cargo test, UI test/build and e2e; confirm `pnpm build` output contains `sw.js`, `manifest.webmanifest` and icons
- [ ] 3.2 Update the verify skill with a check that the built server serves the manifest and worker without a session with the expected cache headers, and run it
