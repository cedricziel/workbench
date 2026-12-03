# installable-console Specification

## Purpose
Makes the console installable as a progressive web app. Covers the web app
manifest and icons, the service worker and its offline shell, content-keyed
cache busting, and the offline indicator.

## Requirements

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
content type. Production builds of the console SHALL register `/sw.js` with
scope `/` and `updateViaCache` `none`. Development builds SHALL NOT register
it.

#### Scenario: Worker is served

- **WHEN** a browser requests `/sw.js` from a built console
- **THEN** the response is `200` with a JavaScript content type

### Requirement: Content-keyed cache busting

Each UI build SHALL produce a service worker whose bytes and cache name are
derived from the contents of every other built file, so that any change to a
built file yields a new worker. The worker SHALL keep one cache per build and
SHALL delete caches from other builds when it activates.

The server SHALL send `Cache-Control: private, max-age=31536000, immutable`
for files under `/assets/*`, and `Cache-Control: no-cache` for the console
HTML, `/manifest.webmanifest`, `/icons/*`, and `/sw.js`. Error responses SHALL
NOT carry a long-lived caching header.

#### Scenario: Content change without a name change

- **WHEN** a built file changes content but keeps its name
- **THEN** the next build's worker has a different build ID and cache name

#### Scenario: New build replaces the cache

- **WHEN** a new console build is deployed and its worker activates
- **THEN** caches created by earlier builds are deleted
- **AND** the new cache holds only that build's assets and shell

#### Scenario: Hashed asset is immutable

- **WHEN** a browser requests an existing file under `/assets/`
- **THEN** the response carries `Cache-Control: private, max-age=31536000, immutable`

#### Scenario: Stable names revalidate

- **WHEN** a browser requests `/`, `/manifest.webmanifest`, an icon, or `/sw.js`
- **THEN** the response carries `Cache-Control: no-cache`

### Requirement: Offline console shell

The service worker SHALL try, without failing its install, to cache its
build's assets and the shell `/`. It SHALL keep only successful, non-redirected
responses. It SHALL handle console navigations network first. It SHALL store a
successful, same-origin, non-redirected HTML response as the shell. It SHALL
serve the stored shell only when the network request fails, and SHALL serve a
built-in offline page when no shell is stored. It SHALL serve `GET /assets/*`
from its cache when present and fill the cache from successful responses. It
SHALL NOT intercept any other request, including non-GET requests and requests
to `/api/*`, `/auth/*`, `/mcp`, `/apps/*`, `/webhooks/*`, the manifest, and
icons. The one exception is a navigation to `/auth/logout`: the worker SHALL
first delete its caches and then go to the network.

#### Scenario: Online navigation reaches the server

- **WHEN** the network is available and a person opens a console route
- **THEN** the response comes from the server, including any login redirect

#### Scenario: Installed app opens offline

- **WHEN** the console was loaded once and the network is unavailable
- **THEN** opening a console route shows the cached console shell

#### Scenario: Expired session during install

- **WHEN** the worker installs while precache requests are redirected to login
- **THEN** the install succeeds and no redirect is stored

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
