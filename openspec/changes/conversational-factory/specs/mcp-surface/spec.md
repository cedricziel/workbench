# Spec Delta

## MODIFIED Requirements

### Requirement: Project-first tool inventory

The MCP `tools/list` response SHALL expose exactly these tools:
`create_project`, `list_projects`, `get_project`, `submit_attempt`,
`list_attempts`, `get_attempt`, and `wait_for_attempt`. No job-shaped or legacy
tool names SHALL be advertised. The same inventory SHALL be returned over every
transport.

#### Scenario: Tool list is project-first

- **WHEN** an MCP client calls `tools/list`
- **THEN** the returned tool names are `create_project`, `list_projects`,
  `get_project`, `submit_attempt`, `list_attempts`, `get_attempt`, and
  `wait_for_attempt`

#### Scenario: Removed tools are not callable

- **WHEN** an MCP client calls a tool name outside that set
- **THEN** the response is a JSON-RPC error with code `-32602`

#### Scenario: Inventory matches across transports

- **WHEN** a client lists tools once over stdio and once over HTTP
- **THEN** both responses contain the same tool names, descriptions, and input
  schemas

### Requirement: Project reading tools

`list_projects` SHALL return all projects newest first. `get_project` SHALL
accept exactly one of a project `id` UUID or a project `slug`, and SHALL return
that project. Supplying both, neither, or an unknown slug SHALL produce a tool
error.

#### Scenario: List projects over MCP

- **WHEN** an MCP client calls `list_projects`
- **THEN** the result is not an error
- **AND** its text content is a JSON array of projects with the newest first

#### Scenario: Get an unknown project

- **WHEN** an MCP client calls `get_project` with an id that does not exist
- **THEN** the result has `isError` true and a message naming the missing project

#### Scenario: Resolve a project by slug

- **WHEN** an MCP client calls `get_project` with `{"slug":"coffee-shop"}` for an
  existing project
- **THEN** the result is not an error and contains that project's UUID

#### Scenario: Reject ambiguous project lookup

- **WHEN** an MCP client calls `get_project` with both `id` and `slug`
- **THEN** the result has `isError` true and no project is returned

### Requirement: MCP transport contract

The MCP server SHALL serve line-delimited JSON-RPC 2.0 over stdio and Streamable
HTTP at `POST /mcp`. Both transports SHALL answer `initialize`, `ping`,
`tools/list`, and `tools/call`, and SHALL NOT answer notifications. Over stdio,
logs SHALL stay on stderr and every stdout line SHALL be a JSON-RPC message.

#### Scenario: Initialize and notifications

- **WHEN** an MCP client sends `initialize` over either transport
- **THEN** the response reports server name `workbench` and a tools capability
- **WHEN** the client then sends a notification without an id
- **THEN** no response is written for the notification

#### Scenario: Stdout stays protocol-clean

- **WHEN** the MCP server runs with logging enabled
- **THEN** every line on stdout is a JSON-RPC message
- **AND** log output appears on stderr

## ADDED Requirements

### Requirement: Streamable HTTP transport

`POST /mcp` SHALL accept a JSON-RPC 2.0 request or notification as a JSON body
and SHALL operate statelessly: no `Mcp-Session-Id` SHALL be issued or required.
A request SHALL receive its JSON-RPC response as `application/json`; a
notification SHALL receive `202 Accepted` with an empty body. `GET /mcp` and
`DELETE /mcp` SHALL return `405 Method Not Allowed` because the server opens no
server-initiated stream and keeps no session. The transport SHALL reject a
request whose `Origin` header is present and does not match the request host
with `403 Forbidden`.

#### Scenario: Call a tool over HTTP

- **WHEN** a client posts an `initialize` request followed by a `tools/call`
  request for `create_project` to `/mcp`
- **THEN** each response is `200` with a matching JSON-RPC result
- **AND** no session header is required between the calls

#### Scenario: Notification over HTTP

- **WHEN** a client posts a JSON-RPC notification to `/mcp`
- **THEN** the response is `202` with an empty body

#### Scenario: Cross-origin request is rejected

- **WHEN** a client posts to `/mcp` with an `Origin` header for another host
- **THEN** the response is `403` and no tool runs

#### Scenario: No server-initiated stream

- **WHEN** a client sends `GET /mcp` or `DELETE /mcp`
- **THEN** the response is `405`

### Requirement: Wait for attempt tool

`wait_for_attempt` SHALL accept a required attempt `id` and an optional
`timeout_ms` integer. It SHALL return the attempt's latest state when the
attempt reaches a terminal stage (`deployed` or `failed`) or when the timeout
elapses. A timeout SHALL NOT be an error. `timeout_ms` SHALL default to 60000
and SHALL be clamped to the range 0 through 300000; `0` SHALL return the
current state immediately. An unknown attempt id SHALL produce a tool error.

#### Scenario: Wait until deployed

- **WHEN** an MCP client calls `wait_for_attempt` for a queued attempt that
  reaches `deployed` within the timeout
- **THEN** the result is not an error
- **AND** the attempt content reports stage `deployed` and its deployment

#### Scenario: Timeout returns current state

- **WHEN** an MCP client calls `wait_for_attempt` with `timeout_ms` shorter than
  the remaining build time
- **THEN** the result is not an error
- **AND** the attempt content reports its current non-terminal stage

#### Scenario: Already terminal

- **WHEN** an MCP client calls `wait_for_attempt` for a `failed` attempt
- **THEN** the result returns immediately with stage `failed` and its error

#### Scenario: Unknown attempt

- **WHEN** an MCP client calls `wait_for_attempt` with an id that does not exist
- **THEN** the result has `isError` true

### Requirement: Structured tool results

Every successful tool result SHALL include both `content` with a JSON text
block and `structuredContent`. Object results SHALL be returned as-is; array
results SHALL be wrapped as `{"items": [...]}` because MCP requires
`structuredContent` to be an object. Tool errors SHALL keep `isError` true and
SHALL report the error as text content.

#### Scenario: Structured project result

- **WHEN** a client calls `create_project` successfully
- **THEN** the result has `isError` false
- **AND** `structuredContent` is the project object
- **AND** the text content parses to the same object

#### Scenario: Array results are wrapped

- **WHEN** a client calls `list_projects` successfully
- **THEN** `structuredContent.items` is the project array
- **AND** the text content parses to that array

#### Scenario: Errors stay textual

- **WHEN** a client calls `get_project` with an unknown id
- **THEN** the result has `isError` true
- **AND** its text content names the missing project

### Requirement: Tool annotations

`tools/list` SHALL advertise `readOnlyHint` true for `list_projects`,
`get_project`, `list_attempts`, `get_attempt`, and `wait_for_attempt`, and
false for `create_project` and `submit_attempt`. Every tool SHALL advertise
`openWorldHint` false and `destructiveHint` false.

#### Scenario: Write tools are marked

- **WHEN** a client lists tools
- **THEN** `create_project` and `submit_attempt` have `readOnlyHint` false
- **AND** every read tool has `readOnlyHint` true

### Requirement: Initialize workflow instructions

The `initialize` result SHALL include instructions describing the project-first
workflow: resolve or create a project, submit an attempt, call
`wait_for_attempt` until terminal, then report the deployment URL.

#### Scenario: Instructions describe the workflow

- **WHEN** an MCP client sends `initialize`
- **THEN** the result's `instructions` mention `create_project`,
  `submit_attempt`, and `wait_for_attempt`
