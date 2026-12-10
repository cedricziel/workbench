## MODIFIED Requirements

### Requirement: Protected HTTP surfaces

When OIDC mode is enabled, every HTTP route SHALL require authentication except
`GET /api/health`, `GET /auth/login`, `GET /auth/callback`, `GET /auth/logout`,
the install metadata `GET /manifest.webmanifest`, `GET /sw.js`, and
`GET /icons/*`, and `POST /webhooks/forgejo` and `POST /webhooks/github`. This
includes `/`, `/api/*`, `/mcp`, `/otlp/*`, static assets under `/assets/*`, and
`/apps/<org>/<project>/*`. Unauthenticated API and MCP requests SHALL return
`401` with a JSON `error` and `WWW-Authenticate: Bearer`; unauthenticated
browser navigation SHALL redirect to `/auth/login` with a local return path.
No protected response body SHALL be served before authentication succeeds, and
a signed-in caller who is not a member of the app's org SHALL receive `404`.
Webhook routes SHALL remain signature-authenticated in both auth modes.

#### Scenario: API request without a credential

- **WHEN** a client calls `GET /api/orgs` without a cookie or bearer token
- **THEN** the response is `401` with a JSON `error` and
  `WWW-Authenticate: Bearer`
- **AND** no org data is returned

#### Scenario: Console redirects to login

- **WHEN** a browser requests `/` without a session
- **THEN** the response redirects to `/auth/login?return_to=/`

#### Scenario: Deployed app requires a session

- **WHEN** a deployed app exists and a browser requests
  `/apps/<org>/<project>/` without a session
- **THEN** the response redirects to login instead of serving the app

#### Scenario: Telemetry relay answers 401

- **WHEN** OIDC is enabled and a client posts to `/otlp/v1/traces` or
  `/otlp/v1/logs` without a credential
- **THEN** the response is `401` with a JSON `error` and
  `WWW-Authenticate: Bearer`
- **AND** the response has no `Location` header
- **AND** the request does not reach the collector

#### Scenario: Health remains public

- **WHEN** a client calls `GET /api/health` without a credential
- **THEN** the response is `200` with status `ok`

#### Scenario: Webhook routes do not require a session

- **WHEN** OIDC mode is enabled and a correctly signed delivery is posted to a
  configured webhook route without a cookie or bearer token
- **THEN** the delivery is processed
- **AND** no redirect or `401` is returned

#### Scenario: Install metadata is public

- **WHEN** a browser requests `/manifest.webmanifest`, `/sw.js`, or an icon
  under `/icons/` without a session
- **THEN** the response is not a login redirect or `401`

#### Scenario: Authenticated request reaches the surface

- **WHEN** a request carries a valid session cookie or bearer token
- **THEN** the protected route answers normally
