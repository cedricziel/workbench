# Spec Delta

## MODIFIED Requirements

### Requirement: Protected HTTP surfaces

With OIDC enabled, every HTTP route SHALL require a session or bearer token except health, login, callback, logout, install metadata, signed webhooks, and the three link-authorized customer sheet routes. All other API, MCP, telemetry, asset, and app routes remain protected. Unauthenticated API and MCP calls SHALL return `401` with a JSON error and bearer challenge; browser navigation SHALL redirect to login with a local path. The server SHALL return no protected body before valid authorization. Foreign app access SHALL return `404`. Webhooks SHALL require signatures in both auth modes.

#### Scenario: API request without a credential
- **WHEN** a client calls `GET /api/orgs` without a cookie or bearer token
- **THEN** the response is `401` with a JSON `error` and `WWW-Authenticate: Bearer`
- **AND** no org data is returned

#### Scenario: Console redirects to login
- **WHEN** a browser requests `/` without a session
- **THEN** the response redirects to `/auth/login?return_to=/`

#### Scenario: Deployed app requires a session
- **WHEN** a deployed app exists and a browser requests `/apps/<org>/<project>/` without a session
- **THEN** the response redirects to login instead of serving the app

#### Scenario: Telemetry relay answers 401
- **WHEN** OIDC is enabled and a client posts to `/otlp/v1/traces` or `/otlp/v1/logs` without a credential
- **THEN** the response is `401` with a JSON `error` and `WWW-Authenticate: Bearer`
- **AND** the response has no `Location` header
- **AND** the request does not reach the collector

#### Scenario: Health remains public
- **WHEN** a client calls `GET /api/health` without a credential
- **THEN** the response is `200` with status `ok`

#### Scenario: Webhook routes do not require a session
- **WHEN** OIDC mode is enabled and a correctly signed delivery is posted to a configured webhook route without a cookie or bearer token
- **THEN** the delivery is processed
- **AND** no redirect or `401` is returned

#### Scenario: Install metadata is public
- **WHEN** a browser requests `/manifest.webmanifest`, `/sw.js`, or an icon under `/icons/` without a session
- **THEN** the response is not a login redirect or `401`

#### Scenario: Authenticated request reaches the surface
- **WHEN** a request carries a valid session cookie or bearer token
- **THEN** the protected route answers normally

#### Scenario: A valid customer link opens only its sheet
- **WHEN** OIDC is enabled and a caller presents a valid sheet token to a listed customer route without a session
- **THEN** the route accepts the link authorization for that sheet only

#### Scenario: An invalid customer link is not public access
- **WHEN** a caller presents an expired, revoked, or malformed sheet token
- **THEN** the route returns `404` and exposes no protected data

## ADDED Requirements

### Requirement: Customer link credentials stay private

The system SHALL keep customer link credentials out of application logs, traces, error bodies, and referrer headers. The public sheet response SHALL set `Referrer-Policy: no-referrer`.

#### Scenario: Redact a customer link
- **WHEN** a request with a customer link succeeds or fails
- **THEN** telemetry and error output contain no link credential
