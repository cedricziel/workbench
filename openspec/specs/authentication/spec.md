# authentication Specification

## Purpose
Defines pluggable authentication for workbench: an OIDC login flow against
Kanidm or any compatible provider, durable sessions, bearer tokens for
automation, and consistent protection of the console, HTTP API, MCP, and
deployed apps.

## Requirements

### Requirement: Selectable authentication mode

The system SHALL support a disabled mode and an OIDC mode. With no auth
configuration, authentication SHALL be disabled and every surface SHALL behave
as it did before this capability. With `WORKBENCH_AUTH=oidc`, authentication
SHALL be enforced on the HTTP surfaces described below. An unknown auth mode,
partial OIDC configuration, or API tokens configured while auth is disabled
SHALL fail startup with a configuration error naming the offending variable.

#### Scenario: Local mode stays open

- **WHEN** the server starts with no `WORKBENCH_AUTH` value and no other auth
  variables
- **THEN** `/`, `/api/projects`, `/mcp`, and `/apps/projects/<slug>/` answer
  without a credential
- **AND** the console reports no signed-in user

#### Scenario: OIDC mode requires complete configuration

- **WHEN** `WORKBENCH_AUTH=oidc` is set but the issuer, client id, client
  secret, or redirect URL is missing
- **THEN** startup fails with a configuration error naming the missing variable
- **AND** the server does not begin listening

#### Scenario: Unknown mode is rejected

- **WHEN** `WORKBENCH_AUTH` is set to a value other than `disabled` or `oidc`
- **THEN** startup fails with a configuration error that lists the supported
  modes

### Requirement: Pluggable OIDC provider

Authentication SHALL be implemented behind a provider boundary so an
OIDC-compatible identity provider can be adopted by configuration alone. The
provider SHALL be discovered from its issuer's OpenID Connect discovery
document, and the system SHALL read the authorization, token, JWKS, and
end-session endpoints from that document rather than hard-coding a vendor.
Provider-specific code SHALL NOT leak into the pipeline, HTTP handlers, MCP
tool handlers, or the console.

#### Scenario: A second OIDC provider needs configuration only

- **WHEN** the issuer, client credentials, and redirect URL point at a
  different OIDC-compatible provider
- **THEN** login and callback use that provider's discovered endpoints
- **AND** no route, pipeline, or tool behavior changes

#### Scenario: Discovery is not hard-coded

- **WHEN** the configured provider publishes non-default authorization, token,
  or JWKS URLs in its discovery document
- **THEN** the system uses the published URLs

### Requirement: Authorization code login with PKCE

`GET /auth/login` SHALL start an OIDC authorization code flow with PKCE
(S256). The system SHALL generate a random state, nonce, and code verifier per
login, store them server-side with a bounded lifetime, and redirect the browser
to the provider's authorization endpoint with the configured scopes and
redirect URI. The state SHALL NOT be accepted more than once and SHALL expire.

#### Scenario: Login redirects to the provider

- **WHEN** a client requests `/auth/login` while OIDC is enabled
- **THEN** the response redirects to the discovered authorization endpoint
- **AND** the URL carries `response_type=code`, the client id, the configured
  redirect URI, a state value, a nonce, and an S256 PKCE challenge

#### Scenario: Return path is preserved safely

- **WHEN** a client requests `/auth/login?return_to=/api/projects`
- **THEN** a successful login redirects to `/api/projects`
- **AND** an absolute, protocol-relative, or otherwise non-local `return_to`
  value is replaced with `/` rather than followed

#### Scenario: State is single use

- **WHEN** a callback repeats a state value that already completed a login
- **THEN** the second callback is rejected with `400`
- **AND** no session is created

#### Scenario: Expired login state is rejected

- **WHEN** a callback arrives after the login state's lifetime has elapsed
- **THEN** the callback is rejected with `400`
- **AND** no session is created

### Requirement: Callback validates the identity

`GET /auth/callback` SHALL exchange the authorization code at the discovered
token endpoint using the stored PKCE verifier, then validate the returned ID
token's signature, issuer, audience, expiry, and nonce. Only after successful
validation SHALL the system create a session. A provider error, missing code,
invalid state, failed exchange, or invalid ID token SHALL return an error
response and SHALL NOT create a session.

#### Scenario: Valid callback creates a session

- **WHEN** the provider redirects back with a valid code and the stored state
- **THEN** the response sets a session cookie and redirects to the stored
  return path
- **AND** the session identity carries the token subject, username, email,
  display name, and groups when present

#### Scenario: Invalid ID token is rejected

- **WHEN** the ID token has an unexpected issuer, audience, nonce, expiry, or
  signature
- **THEN** the callback returns an error response
- **AND** no session cookie is set

#### Scenario: Provider failure is reported

- **WHEN** the provider is unreachable during code exchange or discovery
- **THEN** the callback returns a `502` error response
- **AND** no session is created

#### Scenario: Provider-denied login is reported

- **WHEN** the provider redirects back with an `error` parameter such as
  `access_denied`
- **THEN** the callback returns `400` with the provider error and description
- **AND** no session is created

### Requirement: Durable session cookies

A successful login SHALL issue an opaque, high-entropy session identifier in a
cookie named `workbench_session`. The cookie SHALL be `HttpOnly`, `Path=/`,
`SameSite=Lax`, and `Secure` by default, with a configurable lifetime. Session
records SHALL be persisted and SHALL be rejected after their expiry. Logging
out SHALL delete the server-side session and expire the cookie.

#### Scenario: Session survives a restart

- **WHEN** a user logs in and the server restarts against the same data
  directory
- **THEN** the existing cookie still authenticates until its expiry

#### Scenario: Expired session is rejected

- **WHEN** a request presents a cookie whose session has expired
- **THEN** the session is treated as absent
- **AND** the expired record is removed

#### Scenario: Cookie attributes

- **WHEN** a session cookie is set
- **THEN** it is `HttpOnly`, `Path=/`, `SameSite=Lax`, and includes `Max-Age`
- **AND** it includes `Secure` unless `WORKBENCH_AUTH_COOKIE_SECURE=false`

#### Scenario: Logout ends the session

- **WHEN** an authenticated client requests `/auth/logout`
- **THEN** the session record is deleted and the cookie is expired
- **AND** the client is redirected to the provider's end-session endpoint when
  one is available, otherwise to `/`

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

### Requirement: Identity endpoint and console state

`GET /auth/me` SHALL return the authenticated identity as JSON, including
subject, username, email, display name, and groups. When auth is disabled it
SHALL report an anonymous local identity. The console SHALL show the signed-in
user and a logout control, and SHALL send the browser back through
`/auth/login` when an API call returns `401`.

#### Scenario: Read the signed-in identity

- **WHEN** an authenticated client calls `GET /auth/me`
- **THEN** the response contains that user's subject and username
- **AND** email, display name, and groups when the provider supplied them

#### Scenario: Session expiry returns the user to login

- **WHEN** the console's API call returns `401` because the session expired
- **THEN** the browser navigates to `/auth/login` with the current path as the
  return path

#### Scenario: Logout is visible

- **WHEN** a user is signed in
- **THEN** the console shows the username and a logout link targeting
  `/auth/logout`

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

### Requirement: Customer link credentials stay private

The system SHALL keep customer link credentials out of application logs, traces, error bodies, and referrer headers. The public sheet response SHALL set `Referrer-Policy: no-referrer`.

#### Scenario: Redact a customer link
- **WHEN** a request with a customer link succeeds or fails
- **THEN** telemetry and error output contain no link credential
