# Spec Delta

## ADDED Requirements

### Requirement: Authenticated HTTP transport

When authentication is enabled, the Streamable HTTP MCP endpoint at `POST /mcp`
SHALL require a valid session cookie or bearer token. An unauthenticated
request SHALL return `401` with `WWW-Authenticate: Bearer` and SHALL NOT be
dispatched to a tool. When authentication is disabled, `POST /mcp` SHALL remain
open as before.

#### Scenario: Unauthenticated MCP request

- **WHEN** a client posts a JSON-RPC `tools/list` request to `/mcp` without a
  credential while authentication is enabled
- **THEN** the response is `401` with `WWW-Authenticate: Bearer`
- **AND** no tool list is returned

#### Scenario: Bearer-authenticated MCP request

- **WHEN** a client posts a JSON-RPC request to `/mcp` with a valid bearer token
- **THEN** the request is dispatched and the normal JSON-RPC response is
  returned

#### Scenario: Stdio transport is unaffected

- **WHEN** a local client runs `workbench mcp` over stdio
- **THEN** no HTTP credential is required
- **AND** the tool inventory and responses are unchanged
