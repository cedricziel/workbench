# Spec Delta

## MODIFIED Requirements

### Requirement: Protected HTTP surfaces

When OIDC mode is enabled, every HTTP route SHALL require authentication except
`GET /api/health`, `GET /auth/login`, `GET /auth/callback`,
`GET /auth/logout`, and the install metadata `GET /manifest.webmanifest`,
`GET /sw.js`, and `GET /icons/*`. This includes `/`, `/api/*`, `/mcp`, static
assets under `/assets/*`, and `/apps/projects/*`. Unauthenticated API and MCP
requests SHALL return `401` with a JSON `error` and `WWW-Authenticate: Bearer`;
unauthenticated browser navigation SHALL redirect to `/auth/login` with a local
return path. No protected response body SHALL be served before authentication
succeeds.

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

#### Scenario: Install metadata is public

- **WHEN** a browser requests `/manifest.webmanifest`, `/sw.js`, or an icon
  under `/icons/` without a session
- **THEN** the response is not a login redirect or `401`

#### Scenario: Authenticated request reaches the surface

- **WHEN** a request carries a valid session cookie or bearer token
- **THEN** the protected route answers normally
