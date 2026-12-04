# Proposal

## Why

With OIDC enabled, `GET /.well-known/oauth-protected-resource` advertises the
IdP as the authorization server for `/mcp`. An MCP client that follows that
metadata runs the OAuth flow against the IdP and then presents the resulting
access token to `/mcp`. The server cannot validate that token: the only
credentials it accepts are static bearer tokens and session cookies. Every
client that trusted the metadata therefore ends in `401`. The metadata promises
something the server does not do.

## What Changes

- **No protected-resource metadata.** `GET /.well-known/oauth-protected-resource`
  answers `404` in every auth mode, with auth enabled or disabled.
- **The route stays registered.** The route and its `is_public` entry remain on
  purpose. An unauthenticated discovery probe then gets a clean `404` instead
  of a `302` to the HTML login page.
- **Plain challenge.** `WWW-Authenticate` stays `Bearer`, with no
  `resource_metadata` parameter.
- **OTLP relay answers `401`.** An unauthenticated `POST /otlp/v1/*` returns
  `401` with `WWW-Authenticate: Bearer` and a JSON error body, not a redirect
  to the login page. `/` and `/apps/projects/*` still redirect.

No backwards compatibility: clients that read the metadata get `404`.

## Capabilities

### Modified Capabilities

- `mcp-surface`: removes the "Protected-resource metadata" requirement and
  adds the `404`-in-every-mode behavior.
- `authentication`: "Protected HTTP surfaces" answers `401` for the OTLP relay.

## Dependencies

- `add-opentelemetry` (unarchived) also modifies the `authentication`
  requirement "Protected HTTP surfaces". Whichever change archives second
  rebases its copy of that requirement.

## Impact

- Specs: `mcp-surface`, `authentication`.
- Code: `workbench-server` (`auth`, `web`) and its relay tests.

## Non-goals

- Validating IdP access tokens. Discovery metadata returns when a mode exists
  that can do that.
- Changing static bearer token or session cookie authentication.
- Unregistering the well-known route.
