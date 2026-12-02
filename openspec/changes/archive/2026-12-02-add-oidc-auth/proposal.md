# Proposal

## Why

Workbench currently assumes trusted local use: the console, HTTP API, `/mcp`,
and every deployed app are open to anyone who can reach the port. The README
and deployment docs both say to put it behind an authenticating proxy before
exposing it. That blocks the obvious next step — running workbench for a team
against the existing Kanidm instance — and leaves the paid model endpoint and
repository credentials reachable without a login.

OIDC is the right fit because Kanidm already speaks it, and the same adapter
covers Keycloak, Authentik, and hosted identity providers. The auth boundary
must be a port like every other adapter, so the deployment can swap providers
without touching the pipeline or the surfaces.

## What Changes

- Add an **authentication port** (`AuthProvider` + `Authenticator`) and an
  **OIDC adapter** using authorization code flow with PKCE, discovery, and
  verified ID tokens. Kanidm is the reference deployment; no Kanidm-specific
  code is required beyond standard OIDC discovery.
- Add **sessions**: opaque, HttpOnly session cookies backed by SQLite, with
  expiry, logout, and cleanup. The ID token is retained only to support RP-
  initiated logout at the provider.
- Add `/auth/login`, `/auth/callback`, `/auth/logout`, and `/auth/me` routes.
  Login stores state, nonce, PKCE verifier, and return path server-side; the
  callback validates all of them before creating a session.
- Protect **every HTTP surface except `/api/health` and the auth routes**:
  console, `/api/*`, `/mcp`, and `/apps/projects/*`. Browser requests without a
  session are redirected to login; API and MCP requests get `401` with
  `WWW-Authenticate: Bearer`.
- Add **static bearer tokens** as a second credential for API clients, CI, and
  remote MCP agents that cannot run the browser flow. Tokens are configured by
  name and mapped to an API identity; they never grant a session cookie.
- Keep auth **disabled by default**. `WORKBENCH_AUTH=oidc` turns it on; with no
  auth configuration the existing local/no-auth mode is unchanged.
- Show the signed-in user and a logout action in the console; redirect a `401`
  from the API back through login.
- Wire the new variables through README, architecture and deployment docs, the
  TrueNAS compose template, the deploy script, and CI.
- Add a `verify` pass for login redirect, bearer access, and session expiry.

**Not breaking for local use**: with no `WORKBENCH_AUTH`, routes behave as they
do today. **Breaking for unauthenticated exposure**: once `WORKBENCH_AUTH=oidc`
is set, every surface above requires a credential. There is no dual-read or
legacy auth path.

## Capabilities

### New Capabilities

- `authentication`: pluggable authentication, OIDC login with Kanidm, session
  cookies, bearer tokens, surface protection, and the auth UI contract.

### Modified Capabilities

- `mcp-surface`: the HTTP transport now requires a session cookie or bearer
  token; stdio remains local and trusted.
- `app-hosting`: serving a deployed app now requires authentication when auth
  is enabled.
- `persistence`: sessions are persisted in SQLite so restarts do not log users
  out.

## Impact

- **Code**: `workbench-core` (identity, session, auth ports, auth service,
  config, SQLite session table), `workbench-adapters` (OIDC adapter),
  `workbench-server` (auth routes, middleware, composition root), `ui/` (user
  menu and 401 redirect).
- **Config**: `WORKBENCH_AUTH`, `WORKBENCH_AUTH_ISSUER`,
  `WORKBENCH_AUTH_CLIENT_ID`, `WORKBENCH_AUTH_CLIENT_SECRET`,
  `WORKBENCH_AUTH_REDIRECT_URL`, `WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL`,
  `WORKBENCH_AUTH_SCOPES`, `WORKBENCH_AUTH_SESSION_TTL`,
  `WORKBENCH_AUTH_COOKIE_SECURE`, `WORKBENCH_AUTH_API_TOKENS`.
- **Dependencies**: `openidconnect` (discovery, PKCE, token exchange, ID token
  verification) and `url`; no new database or runtime service.
- **Infrastructure**: Kanidm OAuth2 client registration and redirect URL
  secrets; TrueNAS compose/deploy environment passthrough.
- **Out of scope**: per-user project ownership, role-based authorization,
  refresh tokens, token introspection, and a login UI served by workbench
  itself (the provider hosts login).
