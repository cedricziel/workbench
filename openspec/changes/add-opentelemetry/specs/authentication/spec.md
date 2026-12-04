# Spec Delta

## MODIFIED Requirements

### Requirement: Protected HTTP surfaces

When OIDC mode is enabled, every HTTP route SHALL require authentication except
`GET /api/health`, `GET /auth/login`, `GET /auth/callback`,
and `GET /auth/logout`. This includes `/`, `/api/*`, `/mcp`, `/otlp/*`, static
assets, and `/apps/projects/*`. Unauthenticated API, MCP, and `/otlp/*`
requests SHALL return `401` with a JSON `error` and
`WWW-Authenticate: Bearer`; unauthenticated browser navigation SHALL redirect to
`/auth/login` with a local return path. No protected response body SHALL be
served before authentication succeeds.

#### Scenario: API request without a credential

- **WHEN** a client calls `GET /api/projects` without a cookie or bearer token
- **THEN** the response is `401` with a JSON `error` and `WWW-Authenticate:
Bearer`
- **AND** no project data is returned

#### Scenario: Console redirects to login

- **WHEN** a browser requests `/` without a session
- **THEN** the response redirects to `/auth/login?return_to=/`

#### Scenario: Deployed app requires a session

- **WHEN** a deployed app exists and a browser requests
  `/apps/projects/<slug>/` without a session
- **THEN** the response redirects to login instead of serving the app

#### Scenario: Health remains public

- **WHEN** a client calls `GET /api/health` without a credential
- **THEN** the response is `200` with status `ok`

#### Scenario: Telemetry relay requires a credential

- **WHEN** OIDC is enabled and a client posts to `/otlp/v1/traces` or
  `/otlp/v1/logs` without a credential
- **THEN** the response is `401` with a JSON `error` and `WWW-Authenticate:
Bearer`
- **AND** the request does not reach the collector

#### Scenario: Authenticated request reaches the surface

- **WHEN** a request carries a valid session cookie or bearer token
- **THEN** the protected route answers normally
