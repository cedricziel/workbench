# Tasks

## 1. Auth model, storage, and configuration

- [x] 1.1 Add `Identity`, `Session`, `PendingLogin`, `AuthorizationStart`, `CompletedLogin`, `RequestCredentials`, and the `AuthProvider`, `Authenticator`, and `SessionStore` traits to `workbench-core`; verify the types round-trip through serde where relevant and `cargo test -p workbench-core` passes.
- [x] 1.2 Implement `AuthService` with pending-login storage (single-use state, ten-minute TTL, bounded map), session creation with a random 64-character token, SHA-256 token hashing, expiry checks, logout, and ordered authenticator dispatch; verify unit tests cover state replay, expired state, expired sessions, and authenticator order.
- [x] 1.3 Add a `sessions` table to the existing idempotent SQLite schema and implement `SessionStore` for `SqliteStore`; verify tests cover insert/get/delete/prune and a close-and-reopen round-trip.
- [x] 1.4 Add `AuthConfig`, `OidcConfig`, and `ApiTokenConfig` to `config.rs` reading `WORKBENCH_AUTH`, `WORKBENCH_AUTH_ISSUER`, `WORKBENCH_AUTH_CLIENT_ID`, `WORKBENCH_AUTH_CLIENT_SECRET`, `WORKBENCH_AUTH_REDIRECT_URL`, `WORKBENCH_AUTH_POST_LOGOUT_REDIRECT_URL`, `WORKBENCH_AUTH_SCOPES`, `WORKBENCH_AUTH_SESSION_TTL`, `WORKBENCH_AUTH_COOKIE_SECURE`, and `WORKBENCH_AUTH_API_TOKENS`; verify tests cover disabled, complete OIDC, each missing required value, unknown mode, partial values while disabled, malformed token lists, and secret redaction.
- [x] 1.5 Implement `BearerAuthenticator` and constant-time token comparison; verify tests cover a valid token, unknown token, malformed header, and that no secret appears in `Debug` output.
- [x] 1.6 Implement `SessionAuthenticator` over `SessionStore` with cookie extraction from `Cookie`; verify tests cover a valid cookie, an expired session, and a missing cookie.
- [x] 1.7 Add in-memory test doubles for `SessionStore`, `AuthProvider`, and clock-independent session fixtures under `workbench-core::testing`; verify the auth service tests use them and pass.

## 2. OIDC adapter

- [x] 2.1 Add `openidconnect`, `url`, and `sha2` to the workspace and the relevant crates; verify `cargo check --workspace` resolves them from the existing lockfile or updates it.
- [x] 2.2 Implement `workbench-adapters/src/oidc.rs` with lazy discovery, five-minute metadata/JWKS caching, client construction, PKCE S256 authorization URLs, and the configured scopes; verify `begin` tests assert the authorization URL carries the client id, redirect URI, state, nonce, and S256 challenge.
- [x] 2.3 Implement callback exchange and ID token validation through `id_token.claims`, including issuer, audience, expiry, nonce, and signature, with one cache invalidation and retry; verify tests cover a valid token, wrong nonce, wrong audience, expired token, and a tampered signature.
- [x] 2.4 Map verified claims to `Identity` (subject, `preferred_username`, email, localized name, `groups`, with sensible fallbacks) and retain the raw ID token for logout; verify tests cover Kanidm-shaped claims with and without optional fields.
- [x] 2.5 Implement RP-initiated logout URL construction from the discovered `end_session_endpoint`, returning `None` when the provider does not advertise one; verify tests cover both cases and assert `id_token_hint` and `post_logout_redirect_uri` are encoded.
- [x] 2.6 Add a mock identity provider in adapter tests serving discovery, JWKS, and token endpoints with a fixed ES256 key; verify the adapter test suite passes offline.

## 3. HTTP auth surface

- [x] 3.1 Add `workbench-server/src/auth.rs` with cookie parsing/serialization, `sanitize_return_to`, `/auth/login`, `/auth/callback`, `/auth/logout`, and `/auth/me`; verify tests cover success, provider error, missing state, replayed state, expired state, bad `return_to`, and cleared cookie.
- [x] 3.2 Add the authentication middleware and apply it to the router in `web.rs`; verify unauthenticated `/api/projects` and `/mcp` return `401` with `WWW-Authenticate: Bearer`, `/` and `/apps/projects/<slug>/` redirect to login with a return path, and `/api/health` stays public.
- [x] 3.3 Insert the authenticated `Identity` into request extensions and make `/auth/me` return it; verify a session identity and a bearer identity are both reported, and disabled mode reports anonymous local state.
- [x] 3.4 Wire `AuthService`, the OIDC adapter, and the SQLite session store in `Server::build` and `AppState`, including startup pruning; verify the server builds with auth disabled and with OIDC configuration, and that no provider is constructed when disabled.
- [x] 3.5 Add server integration tests with a scripted provider and in-memory session store covering login-to-session, bearer access to `/api/*` and `/mcp`, protected app serving, protected console, logout, and session expiry; verify the new `tests/auth.rs` suite passes.
- [x] 3.6 Confirm the existing no-auth test suites (`http_api`, `mcp`, `serving`, `end_to_end`, `chat`, `restart`, `failure_isolation`) pass unchanged, proving local mode behavior is preserved.

## 4. Console and operations

- [x] 4.1 Add `/auth/me` fetching, a signed-in user badge, and a logout link to `ui/src/App.tsx`; verify the disabled and authenticated states render without an error banner.
- [x] 4.2 Add a shared 401 handler that navigates to `/auth/login` with the current path as `return_to`, used by the project fetch and the chat adapter; verify typecheck and the SSE unit tests pass.
- [x] 4.3 Pass the new variables through `deploy/truenas/compose.yaml`, `scripts/deploy-truenas.sh`, and `.forgejo/workflows/ci.yml` without printing secrets; verify `python3 scripts/test_deploy_truenas.py` still passes and the compose object contains every auth key.
- [x] 4.4 Document Kanidm client registration, issuer/discovery shape, scopes, redirect and post-logout URLs, bearer token generation, and all new variables in `README.md`, `docs/architecture.md`, and `docs/deployment.md`; verify the variable names match `config.rs` and no example contains a real secret.
- [x] 4.5 Update `.opencode/skills/verify/SKILL.md` with an auth smoke test using bearer tokens against a server started with `WORKBENCH_AUTH=oidc` and an unreachable issuer, covering `401`, bearer `200`, `/mcp` bearer, and public health; verify the commands run end to end.

## 5. Verification and handoff

- [x] 5.1 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, and `cargo test --workspace`; verify all three pass.
- [x] 5.2 Run `cd ui && pnpm install --frozen-lockfile && pnpm test && pnpm build`; verify the UI tests and production build pass.
- [x] 5.3 Run the updated `verify` skill against a throwaway data directory and port; verify login redirects, bearer API/MCP access, public health, a deployed app, and no-auth local mode all behave as specified.
- [x] 5.4 Run `openspec validate add-oidc-auth --strict` and mark this change's tasks complete; verify the change validates before archiving.
