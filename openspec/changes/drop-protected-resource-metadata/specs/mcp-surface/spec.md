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
