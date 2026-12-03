# Spec Delta

## ADDED Requirements

### Requirement: Web app manifest

The server SHALL serve the console's web app manifest at
`GET /manifest.webmanifest` with content type `application/manifest+json`.
The manifest SHALL declare name `workbench`, a short name, `start_url` `/`,
`scope` `/`, `display` `standalone`, a theme color and a background color, and
PNG icons of 192×192 and 512×512 with purpose `any` plus a 512×512 icon with
purpose `maskable`. The console HTML SHALL link the manifest and declare the
theme color and an Apple touch icon.

#### Scenario: Browser reads the manifest

- **WHEN** a browser requests `/manifest.webmanifest`
- **THEN** the response is `200` with content type `application/manifest+json`
- **AND** the body names `start_url` `/` and `display` `standalone`

#### Scenario: Console links install metadata

- **WHEN** a browser loads the console HTML
- **THEN** the document links `/manifest.webmanifest`
- **AND** it declares a `theme-color` and an `apple-touch-icon`

### Requirement: App icons

The server SHALL serve the console's icons under `GET /icons/<file>` with an
image content type matching the file extension. Unknown icon paths SHALL
return `404`.

#### Scenario: Icon is served

- **WHEN** a browser requests an icon named in the manifest
- **THEN** the response is `200` with content type `image/png`

#### Scenario: Unknown icon

- **WHEN** a browser requests `/icons/missing.png`
- **THEN** the response is `404`

### Requirement: Service worker delivery

The server SHALL serve the service worker at `GET /sw.js` with a JavaScript
content type and `Cache-Control: no-cache`. Each UI build SHALL produce a
service worker whose content and cache name differ when the built assets
differ. Production builds of the console SHALL register `/sw.js` with scope
`/`. Development builds SHALL NOT register it.

#### Scenario: Worker revalidates

- **WHEN** a browser requests `/sw.js`
- **THEN** the response carries `Cache-Control: no-cache`

#### Scenario: New build replaces the cache

- **WHEN** a new console build is deployed and its worker activates
- **THEN** caches created by earlier builds are deleted

### Requirement: Offline console shell

The service worker SHALL handle console navigations network first. It SHALL
store a successful, same-origin, non-redirected HTML response as the shell.
It SHALL serve the stored shell only when the network request fails, and SHALL
serve a built-in offline page when no shell is stored. It SHALL serve
`/assets/*`, `/icons/*` and the manifest from its cache when present and fill
the cache from successful responses. It SHALL NOT intercept non-GET requests
or requests to `/api/*`, `/auth/*`, `/mcp`, `/apps/*`, `/webhooks/*`,
`/.well-known/*`, or `/openapi.json`, except that a navigation to
`/auth/logout` SHALL first delete the worker's caches and then go to the
network.

#### Scenario: Online navigation reaches the server

- **WHEN** the network is available and a person opens a console route
- **THEN** the response comes from the server, including any login redirect

#### Scenario: Installed app opens offline

- **WHEN** the console was loaded once and the network is unavailable
- **THEN** opening a console route shows the cached console shell

#### Scenario: API calls are never cached

- **WHEN** the console requests `/api/projects` while offline
- **THEN** the request fails without a cached response

#### Scenario: Logout clears cached shell

- **WHEN** a person navigates to `/auth/logout`
- **THEN** the worker's caches are deleted before the request reaches the server

### Requirement: Offline indicator

The console SHALL show an offline banner while the browser reports that it is
offline, and SHALL hide it when the browser reports that it is online again.

#### Scenario: Connection drops

- **WHEN** the browser fires an `offline` event
- **THEN** the console shows a banner saying it is offline

#### Scenario: Connection returns

- **WHEN** the browser fires an `online` event
- **THEN** the banner disappears
