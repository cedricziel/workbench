# Spec Delta

## MODIFIED Requirements

### Requirement: Protected HTTP surfaces

When OIDC mode is enabled, every HTTP route SHALL require authentication except
`GET /api/health`, `GET /auth/login`, `GET /auth/callback`, `GET /auth/logout`,
the install metadata `GET /manifest.webmanifest`, `GET /sw.js`, and
`GET /icons/*`, and `POST /webhooks/forgejo` and `POST /webhooks/github`. This
includes `/`, `/api/*`, `/mcp`, static assets under `/assets/*`, and
`/apps/projects/*`. Unauthenticated API and
MCP requests SHALL return `401` with a JSON `error` and `WWW-Authenticate:
Bearer`; unauthenticated browser navigation SHALL redirect to `/auth/login` with
a local return path. No protected response body SHALL be served before
authentication succeeds. Webhook routes SHALL remain signature-authenticated in
both auth modes.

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

### Requirement: Authentication secrets stay server-side

The client secret, bearer tokens, session identifiers, authorization codes,
PKCE verifiers, raw ID tokens, webhook secrets, and forge tokens SHALL NOT appear
in URLs exposed to the browser, API responses, log lines, or error messages.
Session identifiers SHALL only travel in the `HttpOnly` cookie. The client
secret, bearer tokens, webhook secrets, and forge tokens SHALL be unreadable
through `Debug` output.

#### Scenario: Secrets are redacted

- **WHEN** configuration, sessions, webhook deliveries, or failed logins are
  logged
- **THEN** the output contains no client secret, bearer token, webhook secret,
  forge token, or session identifier

#### Scenario: Error responses are safe

- **WHEN** a login, callback, or webhook verification fails
- **THEN** the error response describes the failure class without echoing the
  code, verifier, ID token, client secret, signature, or webhook secret

## ADDED Requirements

### Requirement: Webhook signature authentication

Webhook routes SHALL authenticate each delivery with a per-provider HMAC-SHA256
signature over the raw body instead of a session or bearer token. A route whose
provider secret is not configured SHALL return `404`. In disabled and OIDC
modes alike, a missing, malformed, or invalid signature SHALL return `401` and
SHALL NOT create a delivery. Signature comparison SHALL be constant-time.

#### Scenario: Signature is the credential

- **WHEN** a delivery carries a valid provider signature
- **THEN** it is accepted without any other credential

#### Scenario: A session does not substitute for a signature

- **WHEN** a client sends a session cookie or bearer token to a webhook route
  with no signature
- **THEN** the response is `401`
- **AND** no delivery is created

#### Scenario: An unconfigured provider is hidden

- **WHEN** a client posts to the webhook route for a provider with no configured
  secret
- **THEN** the response is `404`
