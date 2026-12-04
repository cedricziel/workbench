# Spec Delta

## REMOVED Requirements

### Requirement: Protected-resource metadata

**Reason**: The server serves RFC 9728 metadata that names the OIDC issuer as
the authorization server for `/mcp`, but it cannot validate an IdP access
token. It only accepts static bearer tokens and session cookies, so every MCP
client that follows the metadata fails with `401`. The endpoint now answers
`404` in every auth mode. Its route and public entry stay registered so an
unauthenticated discovery probe receives a `404` rather than a redirect to the
HTML login page, and `WWW-Authenticate` stays plain `Bearer` with no
`resource_metadata`.

**Migration**: An MCP client authenticates with a static bearer token or a
session cookie. Discovery metadata returns when a mode exists that can validate
IdP tokens.

## ADDED Requirements

### Requirement: No protected-resource metadata

`GET /.well-known/oauth-protected-resource` SHALL answer `404` in every auth
mode (disabled, local, and OIDC). The route SHALL stay registered and public, so
an unauthenticated discovery probe receives `404` and not a redirect to the
login page. The `WWW-Authenticate` challenge SHALL stay a plain `Bearer`, with
no `resource_metadata` parameter.

#### Scenario: Discovery probe without a credential

- **WHEN** OIDC is enabled and a client calls
  `GET /.well-known/oauth-protected-resource` without a credential
- **THEN** the response is `404`
- **AND** it is not a redirect to `/auth/login`

#### Scenario: Auth disabled

- **WHEN** auth is disabled and a client calls
  `GET /.well-known/oauth-protected-resource`
- **THEN** the response is `404`

#### Scenario: Challenge carries no metadata pointer

- **WHEN** an unauthenticated client calls `/mcp` with OIDC enabled
- **THEN** the response is `401` with `WWW-Authenticate: Bearer`
- **AND** the header has no `resource_metadata` parameter
