# Design

## Context

See `proposal.md` for motivation and `specs/authentication/spec.md` for the
behavior contract. Today `workbench-server::web` mounts every route on one
router with no middleware, `AppState` holds the factory, deployments root, and
optional chat service, and `Server::build` is the single composition root.
`SqliteStore` owns one mutexed connection and already runs the schema on open.
The UI is a same-origin React app that fetches `/api/*` directly.

The constraint that shapes the design is pluggability: auth must be another
adapter boundary, selected in `Server::build`, with no branch on provider
identity inside route handlers, the pipeline, or MCP tools.

## Goals / Non-Goals

**Goals:**

- One auth boundary for the console, HTTP API, HTTP MCP, and deployed apps.
- OIDC login that works against Kanidm with configuration only.
- Bearer credentials for agents, CI, and automation.
- Sessions that survive a restart and can be revoked.
- Local no-auth mode stays the default and stays test-friendly.

**Non-Goals:**

- Per-user project ownership or roles; every authenticated principal can act on
  every project in this change.
- Refresh tokens, token introspection, device flow, or back-channel logout.
- A workbench-hosted login form; the provider owns the credential UI.
- Replacing the Forgejo or model credentials with OIDC-derived tokens.

## Decisions

### 1. Ports in core, adapter for OIDC, routes in server

Three boundaries:

```rust
// workbench-core::auth
pub trait AuthProvider: Send + Sync {
    fn name(&self) -> &'static str;
    async fn begin(&self) -> Result<AuthorizationStart>;
    async fn complete(&self, code: &str, pending: &PendingLogin) -> Result<CompletedLogin>;
    async fn logout_url(&self, id_token: Option<&str>) -> Option<String>;
}

pub trait Authenticator: Send + Sync {
    fn name(&self) -> &'static str;
    async fn authenticate(&self, credentials: &RequestCredentials) -> Result<Option<Identity>>;
}

pub trait SessionStore: Send + Sync {
    // insert / get by token hash / delete / prune
}
```

`AuthService` (also core) owns the pending-login map, the session lifetime, and
an ordered list of `Authenticator`s. It creates sessions on callback and
resolves a principal on each request. `workbench-adapters::oidc::OidcProvider`
implements `AuthProvider`. `workbench-server::auth` owns the redirect routes,
cookie parsing, middleware, and `401`/redirect policy.

Alternatives: put the flow in `workbench-server` and only abstract config.
Rejected: a second provider (SAML, trusted proxy headers) would then touch the
router. Put everything in adapters and have the router call an `AuthService`
trait. Rejected: the cookie/session/route policy is HTTP-specific and belongs
at the surface, not in an adapter.

Bearer tokens and cookie sessions are both `Authenticator` implementations, so
adding a forward-auth header authenticator later is one struct and one line in
the composition root.

### 2. `openidconnect` for discovery, PKCE, and ID token validation

Use the `openidconnect` crate (with its `reqwest`/rustls backend) instead of
hand-rolled JWT verification. It provides:

- discovery from `<issuer>/.well-known/openid-configuration` plus the JWKS;
- authorization URL construction with PKCE S256;
- code exchange with `client_secret_basic`, matching Kanidm;
- ID token signature, issuer, audience, expiry, and nonce validation through
  `id_token.claims(&verifier, &nonce)`.

Hand-rolling with `jsonwebtoken` was the alternative. Rejected: signature
algorithm selection, key rotation, issuer/audience checks, and nonce handling
are exactly where subtle auth bugs live. Kanidm signs with ES256 by default and
publishes that in discovery; `openidconnect` follows the metadata.

Discovery is lazy and cached in-process for five minutes. Startup does not
contact the identity provider, so a provider outage does not prevent the
factory from starting; the first login returns `502` until discovery succeeds.
A validation failure invalidates the cache and retries once, which covers key
rotation without a background refresh task.

`groups` and `name` are not part of the typed core claims. After the ID token
is verified, its payload is decoded again for those claims. This is safe
because it happens after signature verification; it avoids a custom
`AdditionalClaims` type and its generic noise.

### 3. Opaque sessions hashed at rest

The browser gets a 64-character random token in `workbench_session`. The
database stores only SHA-256 of that token, so a database read does not yield a
usable cookie. `SessionStore::get` hashes the presented token before lookup.

The cookie is `HttpOnly; Path=/; SameSite=Lax; Max-Age=<ttl>`, plus `Secure`
unless explicitly disabled for plain-HTTP development. `SameSite=Lax` permits
the top-level OIDC redirect back to workbench while blocking cross-site form
submissions; the API also requires JSON, which a cross-site form cannot send.

Sessions live in the existing SQLite database (`sessions` table) rather than in
memory, so a redeploy or crash does not log everyone out. The table is created
by the existing idempotent schema batch; no migration code is introduced. A
startup prune removes expired rows, and every read treats an expired row as
absent.

Alternative: signed stateless cookies. Rejected: logout and revocation would
need a denylist, and identity changes would be frozen until expiry.

### 4. Pending login state is in-memory and single-use

`/auth/login` asks the provider for a fresh state, nonce, and code verifier and
stores them in a mutexed map keyed by state with a ten-minute TTL and a small
cap. `/auth/callback` removes the entry before exchanging the code, so a
replayed state cannot create a second session. A restart invalidates in-flight
logins only; completed sessions are in SQLite.

The return path is stored server-side with the pending login, never in the
provider redirect. The callback redirects to it only after
`sanitize_return_to` confirms it is a local absolute path (`/...`, not `//` or
`/\`, no control characters); otherwise it redirects to `/`. This removes the
open-redirect class entirely.

### 5. Bearer tokens are a credential, not a session

`WORKBENCH_AUTH_API_TOKENS` is parsed once at startup into `name=token` pairs.
`BearerAuthenticator` compares the presented token against each configured
value in constant time for equal-length inputs and returns
`Identity { subject: "api:<name>", username: <name>, groups: ["api"] }`. It
never sets a cookie and never touches the session table. Tokens are redacted
from `Debug` and are not logged.

Alternative: validate Kanidm-issued access tokens by introspection. Rejected
for this change: it adds a second provider dependency and token lifecycle to
the request path. Static named tokens fit CI and MCP clients, and introspection
can become another `Authenticator` later.

### 6. Middleware decides once per request

One `axum::middleware::from_fn_with_state` layer wraps the whole router. It:

1. bypasses when auth is disabled;
2. permits `/api/health` and the `/auth/login`, `/auth/callback`,
   `/auth/logout` routes;
3. extracts `Authorization` and `Cookie` into `RequestCredentials` and asks
   `AuthService` for an identity, trying bearer first (cheap) then session;
4. inserts `Identity` into request extensions and continues;
5. otherwise returns `401` with `WWW-Authenticate: Bearer` for `/api/*` and
   `/mcp`, and a `302` to `/auth/login?return_to=<original>` for browser
   navigation.

The route handlers do not repeat auth checks. `/auth/me` reads the extension;
`/mcp` and the app-serving handlers run unchanged after the middleware.

Alternative: per-route extractors. Rejected: forgetting one route would expose
a surface, and the default must be protected. The bypass list is short and
explicit.

### 7. Configuration is all-or-nothing

`WORKBENCH_AUTH` selects the mode. `disabled` (or absent) leaves today's
behavior. `oidc` requires issuer, client id, client secret, and redirect URL.
Any auth variable set while auth is disabled fails startup, so a typo cannot
silently leave the server open. Unknown modes fail with the supported list.

`WORKBENCH_AUTH_SESSION_TTL` defaults to 8 hours.
`WORKBENCH_AUTH_SCOPES` defaults to `openid profile email groups`.
`WORKBENCH_AUTH_COOKIE_SECURE` defaults to `true`.
`WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL` is optional; when absent, logout
redirects to `/` because Kanidm versions differ on advertising an end-session
endpoint. The issuer value is the OIDC issuer, e.g.
`https://idm.example.com/oauth2/openid/workbench`, not the discovery URL.

### 8. Console shows identity and reacts to 401

The UI fetches `/auth/me`, renders the username and a logout link, and treats a
`401` from `/api/projects` or `/api/chat` as "session gone": navigate to
`/auth/login?return_to=<current path>`. This is a client convenience; the
server is already the enforcement point.

### 9. HTTP MCP authenticates, stdio stays local

`POST /mcp` goes through the same middleware, so a remote agent must send a
bearer token (or share the browser session). `workbench mcp` is a local child
process and is unchanged. This matches the deployment model: HTTP MCP is for
the network, stdio is for a trusted local client.

### 10. Deployment wiring

The TrueNAS compose template, the deploy script's compose object, and CI pass
through the new variables. The client secret and bearer tokens are secrets,
never printed. Kanidm registration is documented as:

```sh
kanidm system oauth2 create workbench "Workbench" https://workbench.example.com
kanidm system oauth2 add-redirect-url workbench \
  https://workbench.example.com/auth/callback
kanidm system oauth2 update-scope-map workbench <group> \
  openid profile email groups
kanidm system oauth2 show-basic-secret workbench
```

`WORKBENCH_AUTH_ISSUER` is
`https://idm.example.com/oauth2/openid/workbench`. If the Kanidm version does
not publish `end_session_endpoint`, logout clears the local session and
returns to `/`; the Kanidm SSO session remains and a new login completes
silently.

## Risks / Trade-offs

- **Identity-provider outage** → discovery is lazy, so the factory still
  starts; login returns `502`; existing sessions and bearer tokens keep
  working.
- **Provider key rotation** → metadata and JWKS cached for five minutes, with
  one invalidate-and-retry on validation failure.
- **Session theft via XSS** → `HttpOnly` cookie; the UI has no HTML injection
  path; `SameSite=Lax`. There is no CSP yet, which remains a hardening item.
- **Static bearer tokens** → long-lived and manually rotated; documented as
  secrets, compared in constant time, never logged. Per-client expiry can
  replace them later.
- **Logout at Kanidm** → some versions omit `end_session_endpoint`; local
  logout is guaranteed, provider logout is best-effort.
- **Protected static assets** → an unauthenticated browser is redirected
  before the SPA loads; nothing loads assets anonymously. Health checks use
  `/api/health`, which stays public.
- **No multi-tenancy** → any signed-in user can see every project. Documented
  in the security posture and left on the roadmap.
- **Testing without a live Kanidm** → adapter tests use a mock discovery/token/
  JWKS server and a fixed ES256 key; server tests use a scripted provider and
  an in-memory session store.

## Migration Plan

1. Ship the core types, session table, config, and OIDC adapter. With no auth
   environment the behavior is unchanged.
2. Ship the auth routes, middleware, UI identity, and bearer support. Local
   developers and tests keep using no-auth mode.
3. Configure Kanidm, set the auth secrets, and redeploy. Existing projects and
   attempts stay readable to any signed-in user; the `sessions` table is
   created on first open.

Rollback is the previous image; unset `WORKBENCH_AUTH` and the server returns to
the open local mode. Session rows are inert when auth is disabled.

## Open Questions

- Whether to add project ownership after authentication — deliberately left to
  a separate change because it touches the schema, MCP identity, and every
  read path.
- Whether to validate Kanidm access tokens through introspection instead of
  static bearer tokens — a second authenticator, not a change to this design.
