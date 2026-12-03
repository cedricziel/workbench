# Spec Delta

## REMOVED Requirements

### Requirement: MCP transport contract

**Reason**: Revision `2026-07-28` removes the `initialize` handshake and `ping`.
Protocol version and capabilities now travel on every request, so a transport
requirement built around `initialize` no longer describes the server.

**Migration**: Clients call `server/discover` once, then include
`io.modelcontextprotocol/protocolVersion` and
`io.modelcontextprotocol/clientCapabilities` in every request's `_meta`. Stdio
framing and the rule that stdout carries only JSON-RPC messages are retained by
the new stdio requirement below.

### Requirement: Initialize workflow instructions

**Reason**: There is no `initialize` result. The workflow guidance moves to
`server/discover`.

**Migration**: Read `instructions` from the `server/discover` result.

### Requirement: Structured tool results

**Reason**: `structuredContent` may be any JSON value in `2026-07-28`, so the
array-wrapping rule no longer applies, and results now also carry
`resultType`.

**Migration**: Read the array directly from `structuredContent`. The text
content still parses to the same value.

### Requirement: Tool annotations

**Reason**: The old requirement fixes `destructiveHint` to false, which
misdescribes every delete tool, and has no idempotence flag.

**Migration**: Read the new safety annotations requirement. Clients that ignore
the extra hints are unaffected.

### Requirement: Streamable HTTP transport

**Reason**: The endpoint now enforces the revision's request metadata headers
and error/status mapping, and is served by the official SDK rather than the
hand-written dispatcher.

**Migration**: Send `MCP-Protocol-Version`, `Mcp-Method`, and `Mcp-Name` as the
revision requires. No session is issued.

## ADDED Requirements

### Requirement: Discovery and protocol negotiation

The server SHALL implement `server/discover` and SHALL report only protocol
version `2026-07-28` as supported. The result SHALL include `supportedVersions`,
`capabilities` with a `tools` capability, server identity under
`_meta["io.modelcontextprotocol/serverInfo"]`, `instructions`, `ttlMs`, and
`cacheScope`. A request declaring any other protocol version SHALL be rejected
with error code `-32022` and `data.supported` listing `2026-07-28`.

#### Scenario: Discover the server

- **WHEN** a client calls `server/discover`
- **THEN** the result reports `supportedVersions` containing `2026-07-28`
- **AND** it includes the server name and version
- **AND** it includes instructions mentioning `create_project`,
  `submit_attempt`, and `wait_for_attempt`

#### Scenario: Unsupported version is rejected

- **WHEN** a request declares protocol version `2025-11-25`
- **THEN** the response is error `-32022`
- **AND** `data.supported` contains `2026-07-28`

#### Scenario: Legacy handshake is refused

- **WHEN** a client sends `initialize`
- **THEN** the response is error `-32601`
- **AND** the error names the supported revision

### Requirement: Per-request metadata

Every request SHALL carry `params._meta` with
`io.modelcontextprotocol/protocolVersion` and
`io.modelcontextprotocol/clientCapabilities`. A request missing either required
field SHALL be rejected with error code `-32602`; over HTTP the status SHALL be
`400`. The server SHALL NOT infer protocol version or capabilities from an
earlier request on the same connection.

#### Scenario: Missing metadata is rejected

- **WHEN** a client sends `tools/list` without `_meta`
- **THEN** the response is error `-32602`
- **AND** no tool list is returned

#### Scenario: Metadata is not carried across requests

- **WHEN** a client sends one valid request and then a request without `_meta`
- **THEN** the second request is rejected even though the first succeeded

### Requirement: Result envelope and caching

Every result SHALL include `resultType` set to `"complete"` and server identity
under `_meta["io.modelcontextprotocol/serverInfo"]`. `server/discover` and
`tools/list` SHALL include `ttlMs` and `cacheScope`; both SHALL use a
non-negative `ttlMs` and `cacheScope` `"public"`. The tool catalog SHALL be
returned in a deterministic order that does not change while the registry is
unchanged.

#### Scenario: Every result is typed

- **WHEN** a client calls `server/discover`, `tools/list`, or `tools/call`
- **THEN** each result has `resultType` `"complete"`
- **AND** each result identifies the server in `_meta`

#### Scenario: Catalog caching hints are present

- **WHEN** a client calls `tools/list`
- **THEN** the result has a non-negative `ttlMs`
- **AND** `cacheScope` is `"public"`

#### Scenario: Tool order is stable

- **WHEN** a client calls `tools/list` twice
- **THEN** both responses contain the same tool names in the same order

### Requirement: Complete tool definitions

Every tool in `tools/list` SHALL have a non-empty `title`, an `inputSchema`, and
an `outputSchema` describing its success value. The `outputSchema` SHALL be
self-contained: every `$ref` SHALL resolve within that tool's schema and no
`$ref` SHALL point at the OpenAPI components document.

#### Scenario: Tool output schemas resolve

- **WHEN** a client lists tools
- **THEN** every tool has an `outputSchema`
- **AND** every `$ref` inside it starts with `#/$defs/`
- **AND** every referenced definition exists in the same schema

#### Scenario: Structured results satisfy the declared root

- **WHEN** a client calls a tool and reads `structuredContent`
- **THEN** its top-level JSON type matches the tool's `outputSchema` root type

### Requirement: Tool results are complete and unwrapped

Every successful tool result SHALL include `content` with a JSON text block and
`structuredContent` carrying the tool's value unchanged. A tool whose value is
an array SHALL return `structuredContent` as that array; it SHALL NOT be wrapped
in an object. Tool errors SHALL keep `isError` true and SHALL report the error
as text content.

#### Scenario: Structured project result

- **WHEN** a client calls `create_project` successfully
- **THEN** the result has `isError` false and `resultType` `"complete"`
- **AND** `structuredContent` is the project object
- **AND** the text content parses to the same object

#### Scenario: Array results stay arrays

- **WHEN** a client calls `list_projects` or `list_attempts` successfully
- **THEN** `structuredContent` is the JSON array itself
- **AND** the text content parses to that array

#### Scenario: Errors stay textual

- **WHEN** a client calls `get_project` with an unknown id
- **THEN** the result has `isError` true and `resultType` `"complete"`
- **AND** its text content names the missing project

### Requirement: Tool safety annotations

`tools/list` SHALL advertise `readOnlyHint` true for every read tool and false
for every tool that changes state. It SHALL advertise `destructiveHint` true for
`delete_project`, `delete_stage`, and `delete_work_item` and false for every
other tool. It SHALL advertise `idempotentHint` true for reads, renames, stage
edits, moves, deletes, and `update_work_item`, and false for creates, attempt
submission, and starting a card. Every tool SHALL advertise `openWorldHint`
false and SHALL carry a non-empty human-readable `title`.

#### Scenario: Destructive tools are marked

- **WHEN** a client lists tools
- **THEN** `delete_project`, `delete_stage`, and `delete_work_item` have
  `destructiveHint` true
- **AND** every other tool has `destructiveHint` false

#### Scenario: Read tools are marked

- **WHEN** a client lists tools
- **THEN** every read tool has `readOnlyHint` true
- **AND** every mutating tool has `readOnlyHint` false

#### Scenario: Tool titles are present

- **WHEN** a client lists tools
- **THEN** every tool has a non-empty `title`

### Requirement: Streamable HTTP endpoint

`POST /mcp` SHALL accept a single JSON-RPC 2.0 request or notification as a JSON
body and SHALL operate statelessly: no `Mcp-Session-Id` SHALL be issued or
required. A request SHALL receive its JSON-RPC response as `application/json`; a
notification SHALL receive `202 Accepted` with an empty body. A malformed body
SHALL return `400` with a JSON-RPC error. An unknown RPC method SHALL return
`404` with error code `-32601`. `GET /mcp` and `DELETE /mcp` SHALL return `405
Method Not Allowed`. The transport SHALL reject a request whose `Origin` header
is present and does not match the request host with `403 Forbidden`.

#### Scenario: Call a tool over HTTP

- **WHEN** a client posts a `tools/call` request for `create_project` to `/mcp`
  with the required metadata headers
- **THEN** the response is `200` with a matching JSON-RPC result
- **AND** no session header is required between calls

#### Scenario: Notification over HTTP

- **WHEN** a client posts a JSON-RPC notification to `/mcp`
- **THEN** the response is `202` with an empty body

#### Scenario: Unknown method over HTTP

- **WHEN** a client posts a request for a method the server does not implement
- **THEN** the response is `404` with error code `-32601`

#### Scenario: Cross-origin request is rejected

- **WHEN** a client posts to `/mcp` with an `Origin` header for another host
- **THEN** the response is `403` and no tool runs

#### Scenario: No session or server-initiated stream

- **WHEN** a client sends `GET /mcp` or `DELETE /mcp`
- **THEN** the response is `405`

### Requirement: HTTP request metadata headers

Every `POST /mcp` request SHALL include `MCP-Protocol-Version` and `Mcp-Method`.
A `tools/call` request SHALL also include `Mcp-Name`. Header values SHALL match
the corresponding body values, comparing header names case-insensitively and
decoding a `=?base64?…?=` encoded value before comparison. A missing or
mismatched header SHALL return `400` with error code `-32020`, and no tool SHALL
run.

#### Scenario: Valid headers are accepted

- **WHEN** a client posts `tools/call` with `MCP-Protocol-Version` matching
  `_meta`, `Mcp-Method: tools/call`, and `Mcp-Name` matching the tool name
- **THEN** the request is dispatched normally

#### Scenario: Missing header is rejected

- **WHEN** a client posts a request without `Mcp-Method`
- **THEN** the response is `400` with error `-32020`
- **AND** no tool runs

#### Scenario: Version header mismatch is rejected

- **WHEN** `MCP-Protocol-Version` differs from the request's `_meta` version
- **THEN** the response is `400` with error `-32020`

#### Scenario: Encoded tool name is decoded

- **WHEN** `Mcp-Name` is a base64 sentinel encoding of the tool name
- **THEN** the request is dispatched as if it were plain

### Requirement: Stdio transport stays protocol-clean

The MCP server SHALL serve one JSON-RPC message per line over stdio, SHALL write
no log output to stdout, SHALL leave logs on stderr, and SHALL NOT answer a
notification. It SHALL NOT require HTTP metadata headers on stdio.

#### Scenario: Stdout stays protocol-clean

- **WHEN** the server runs with logging enabled
- **THEN** every line on stdout is a JSON-RPC message
- **AND** log output appears on stderr

#### Scenario: Notifications are not answered

- **WHEN** a client sends a notification without an id over stdio
- **THEN** no response is written
