# Proposal

## Why

The console only runs in a browser tab. People who keep it open all day want
it as an app with its own window, icon and task-switcher entry. If the network
drops or the server restarts, the tab shows a browser error page instead of
the console.

## What Changes

- Serve a **web app manifest** at `/manifest.webmanifest` with name, start URL,
  standalone display, theme colors, and 192, 512 and maskable PNG icons.
- Serve **app icons** under `/icons/` and link the manifest, theme color and
  Apple touch icon from the console HTML.
- Serve a **service worker** at `/sw.js`. Each UI build emits its own copy. It
  caches the console shell and hashed assets so that the installed app opens
  offline. API, event stream, auth, MCP, deployed apps and webhooks always go
  to the network.
- **Bust caches by content.** The worker's build ID hashes every built file,
  and each build gets its own cache, which replaces the old one. Hashed
  assets are served as immutable. HTML, manifest, icons and the worker always
  revalidate.
- Show an **offline banner** in the console while the browser reports no
  connection.
- Make `/manifest.webmanifest`, `/icons/*` and `/sw.js` **public** when OIDC
  is on. Browsers fetch the manifest without cookies. These files contain no
  user data.

## Non-Goals

- Offline data: boards, chats and attempts are not cached and cannot be
  edited offline.
- Push notifications, background sync, and install prompts drawn by the app.
- Making deployed apps under `/apps/projects/*` installable.

## Impact

- `ui/`: manifest and icons in `public/`, a service worker template, a Vite
  plugin that emits `sw.js`, registration in `main.tsx`, offline banner in the
  shell.
- `crates/workbench-server`: three routes serving embedded files, the
  `application/manifest+json` content type, and new public paths in `auth.rs`.
- Specs: new `installable-console` capability; `authentication` changes its
  public path list.
