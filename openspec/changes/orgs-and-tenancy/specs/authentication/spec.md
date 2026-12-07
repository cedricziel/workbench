# Spec Delta

## MODIFIED Requirements

### Requirement: Bearer token authentication

The system SHALL accept per-user API tokens as an alternative credential for
non-browser clients. A signed-in person SHALL create a token at
`POST /api/tokens` with a name; the response SHALL contain the raw token exactly
once and the server SHALL store only its SHA-256 hash.

A request carrying `Authorization: Bearer <token>` SHALL be authenticated as the
token's owner, without setting a cookie or creating a session. A revoked or
unknown token SHALL not authenticate. A person SHALL list their tokens at
`GET /api/tokens` and revoke one at `DELETE /api/tokens/:id`; neither response
SHALL contain a token value.

The static `WORKBENCH_AUTH_API_TOKENS` list SHALL be removed.

#### Scenario: Bearer token authenticates an API call

- **WHEN** a person creates a token and a client sends
  `Authorization: Bearer <token>` to `/api/orgs`
- **THEN** the request is authorized without a session cookie
- **AND** `/auth/me` reports the token owner's identity

#### Scenario: Bearer token authenticates MCP

- **WHEN** a remote MCP client sends a valid bearer token to `POST /mcp`
- **THEN** the JSON-RPC request is processed as the token owner

#### Scenario: Invalid bearer token is rejected

- **WHEN** a client sends a malformed, unknown or revoked bearer token
- **THEN** a protected API or MCP request returns `401` with
  `WWW-Authenticate: Bearer`
- **AND** no request body data is returned

#### Scenario: Tokens are never exposed

- **WHEN** a response, log line, or error is produced
- **THEN** it contains no stored or raw token value

#### Scenario: Revocation takes effect immediately

- **WHEN** a person revokes a token and a client presents it
- **THEN** the request returns `401`

### Requirement: Protected HTTP surfaces

When OIDC mode is enabled, every HTTP route SHALL require authentication except
`GET /api/health`, `GET /auth/login`, `GET /auth/callback`, `GET /auth/logout`,
the install metadata `GET /manifest.webmanifest`, `GET /sw.js`, and
`GET /icons/*`, and `POST /webhooks/forgejo` and `POST /webhooks/github`. This
includes `/`, `/api/*`, `/mcp`, static assets under `/assets/*`, and
`/apps/<org>/<project>/*`. Unauthenticated API and MCP requests SHALL return
`401` with a JSON `error` and `WWW-Authenticate: Bearer`; unauthenticated browser
navigation SHALL redirect to `/auth/login` with a local return path. No protected
response body SHALL be served before authentication succeeds, and a signed-in
caller who is not a member of the app's org SHALL receive `404`. Webhook routes
SHALL remain signature-authenticated in both auth modes.

#### Scenario: API request without a credential

- **WHEN** a client calls `GET /api/orgs` without a cookie or bearer token
- **THEN** the response is `401` with a JSON `error` and `WWW-Authenticate:
Bearer`
- **AND** no org data is returned

#### Scenario: Console redirects to login

- **WHEN** a browser requests `/` without a session
- **THEN** the response redirects to `/auth/login?return_to=/`

#### Scenario: Deployed app requires a session

- **WHEN** a deployed app exists and a browser requests
  `/apps/<org>/<project>/` without a session
- **THEN** the response redirects to login instead of serving the app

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
