# mcp-surface Specification

## Purpose

Defines the project-first MCP surface: tools to create and read projects, start
and inspect attempts, and the unchanged JSON-RPC stdio transport contract.

## Requirements

### Requirement: Project-first tool inventory

The MCP `tools/list` response SHALL expose exactly these tools:
`create_project`, `list_projects`, `get_project`, `update_project`,
`delete_project`, `submit_attempt`, `list_attempts`, `get_attempt`,
`wait_for_attempt`, `get_health`, `get_overview`, `get_board`, `create_stage`,
`update_stage`, `delete_stage`, `create_work_item`, `get_work_item`,
`update_work_item`, `move_work_item`, `delete_work_item`, and `start_work_item`.
No job-shaped or legacy tool names SHALL be advertised. The inventory SHALL be
generated from the shared operation registry, with `wait_for_attempt` as the
only tool that has no HTTP counterpart. The same inventory SHALL be returned
over every transport.

#### Scenario: Tool list is project-first

- **WHEN** an MCP client calls `tools/list`
- **THEN** the returned tool names are `create_project`, `list_projects`,
  `get_project`, `update_project`, `delete_project`, `submit_attempt`,
  `list_attempts`, `get_attempt`, `wait_for_attempt`, `get_health`,
  `get_overview`, `get_board`, `create_stage`, `update_stage`, `delete_stage`,
  `create_work_item`, `get_work_item`, `update_work_item`, `move_work_item`,
  `delete_work_item`, and `start_work_item`

#### Scenario: Removed tools are not callable

- **WHEN** an MCP client calls a tool name outside that set
- **THEN** the response is a JSON-RPC error with code `-32602`

#### Scenario: Inventory matches across transports

- **WHEN** a client lists tools once over stdio and once over HTTP
- **THEN** both responses contain the same tool names, descriptions, and input
  schemas

### Requirement: create_project tool

`create_project` SHALL accept an optional `name` string and SHALL create a
project with the same identity, slug, repository, and deployment URL rules as
the HTTP project creation endpoint. It SHALL return the project JSON as text
content.

#### Scenario: Create a project over MCP

- **WHEN** an MCP client calls `create_project` with `{"name":"Coffee Shop"}`
- **THEN** the result is not an error
- **AND** its text content is a project JSON object with slug `coffee-shop`, a
  UUID id, a repository URL, and the `/apps/projects/coffee-shop/` URL

#### Scenario: Invalid project arguments are tool errors

- **WHEN** an MCP client calls `create_project` with a non-string `name`
- **THEN** the result has `isError` true and an error message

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

### Requirement: Attempt submission requires a project

`submit_attempt` SHALL accept a required `project_id` and a required non-empty
`prompt`, and SHALL start an attempt on that project. It SHALL return the
queued attempt JSON. A missing `project_id` or an unknown project SHALL produce
a tool error rather than an attempt.

#### Scenario: Submit an attempt to an existing project

- **WHEN** an MCP client calls `submit_attempt` with an existing `project_id` and
  a prompt
- **THEN** the result is not an error
- **AND** its text content is an attempt JSON with that `project_id`, a UUID id,
  and stage `queued`

#### Scenario: Missing project id is rejected

- **WHEN** an MCP client calls `submit_attempt` without `project_id`
- **THEN** the result has `isError` true and an error message
- **AND** no attempt is created

#### Scenario: Unknown project id is rejected

- **WHEN** an MCP client calls `submit_attempt` with a project id that does not
  exist
- **THEN** the result has `isError` true and an error message
- **AND** no attempt is created

### Requirement: Attempt reading tools

`list_attempts` SHALL accept a required project `id` and return that project's
attempts newest first. `get_attempt` SHALL accept a required attempt `id` and
return that attempt, including stage, logs, error, and deployment.

#### Scenario: List a project's attempts over MCP

- **WHEN** an MCP client calls `list_attempts` with an existing project id
- **THEN** the result is not an error
- **AND** its text content contains only that project's attempts, newest first

#### Scenario: Read one attempt over MCP

- **WHEN** an MCP client calls `get_attempt` with an attempt id
- **THEN** the result is not an error
- **AND** its text content is the attempt JSON with its current stage and logs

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

### Requirement: Project management tools

`update_project` SHALL accept a project `id` and a non-empty `name` and return
the updated project. `delete_project` SHALL accept a project `id` and return the
soft-deleted project with a non-null `deleted_at`. `get_health` SHALL take no
arguments and return the same status and counts as `GET /api/health`. Arguments
outside each tool's schema SHALL produce an `isError` result.

#### Scenario: Rename a project over MCP

- **WHEN** an MCP client calls `update_project` with a live project id and a new
  name
- **THEN** the result is not an error
- **AND** its text content is the project JSON with the new name and an
  unchanged slug

#### Scenario: Delete a project over MCP

- **WHEN** an MCP client calls `delete_project` with a live project id
- **THEN** the result is not an error
- **AND** its text content is the project JSON with a non-null `deleted_at`
- **AND** `list_projects` no longer includes it

#### Scenario: Invalid management arguments

- **WHEN** an MCP client calls `update_project` with a blank name or
  `delete_project` with an unknown id
- **THEN** the result has `isError` true and an error message

#### Scenario: Read health over MCP

- **WHEN** an MCP client calls `get_health`
- **THEN** the result is not an error
- **AND** its text content reports status `ok`, a live project count, and an
  attempt count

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
`get_project`, `list_attempts`, `get_attempt`, `wait_for_attempt`, and
`get_health`, and false for `create_project`, `update_project`,
`delete_project`, and `submit_attempt`. Every tool SHALL advertise
`openWorldHint` false and `destructiveHint` false.

#### Scenario: Write tools are marked

- **WHEN** a client lists tools
- **THEN** `create_project`, `update_project`, `delete_project`, and
  `submit_attempt` have `readOnlyHint` false
- **AND** every read tool has `readOnlyHint` true

### Requirement: Initialize workflow instructions

The `initialize` result SHALL include instructions describing the project-first
workflow: resolve or create a project, submit an attempt, call
`wait_for_attempt` until terminal, then report the deployment URL.

#### Scenario: Instructions describe the workflow

- **WHEN** an MCP client sends `initialize`
- **THEN** the result's `instructions` mention `create_project`,
  `submit_attempt`, and `wait_for_attempt`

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

### Requirement: Board tools

The MCP surface SHALL expose the board through the same operations as HTTP.
`get_board` SHALL accept a project id and return its ordered stages and items.
`get_work_item` SHALL return the item and its linked attempts newest first.
Stage and item create, update, move, and delete SHALL follow the board's
validation rules, including empty-stage deletion, the last-stage rule, the
one-active-attempt rule, and success-routing cycle rejection. `start_work_item`
SHALL start an attempt from the item.

Invalid arguments and refused operations SHALL be tool errors with `isError`
true, not protocol errors. Unknown tools SHALL remain protocol errors.

#### Scenario: Read a board over MCP

- **WHEN** an MCP client calls `get_board` for a live project
- **THEN** the result is not an error
- **AND** the text content is the ordered board with each item's latest attempt

#### Scenario: Move a card over MCP

- **WHEN** an MCP client calls `move_work_item` with a target stage and index
- **THEN** the card moves and the new order is visible on the next board read
- **AND** entering an auto-start stage queues an attempt

#### Scenario: Refused stage edit is a tool error

- **WHEN** an MCP client sets a success target that would close a cycle
- **THEN** the result has `isError` true and names the cycle
- **AND** the stage keeps its previous target

#### Scenario: Start a card over MCP

- **WHEN** an MCP client calls `start_work_item` for an idle item
- **THEN** the result is not an error
- **AND** it returns the queued attempt with the item id and origin stage
