# mcp-surface Specification

## Purpose

Defines the MCP surface: the project-first tool inventory, factory resources,
workflow prompts, attempt tasks, and the stateless stdio and Streamable HTTP
transports that serve protocol revision `2026-07-28`.

## Requirements

### Requirement: Project-first tool inventory

The MCP `tools/list` response SHALL expose exactly 63 tools. The inventory SHALL be generated from the shared operation registry and remain deterministic across transports. `wait_for_attempt` SHALL be the only tool without an HTTP counterpart. Discovery approval and decision answers SHALL be HTTP operations performed by a person. Decision read tools SHALL use the transport actor's org membership.

#### Scenario: Tool list is project-first

- **WHEN** an MCP client calls `tools/list`
- **THEN** the returned tool names are `get_health`, `create_org`, `list_orgs`,
  `get_org`, `update_org`, `delete_org`, `list_members`, `update_member`,
  `remove_member`, `create_project`, `list_projects`, `get_project`, `update_project`,
  `delete_project`, `submit_attempt`, `list_attempts`, `get_attempt`, `get_overview`,
  `get_board`, `create_stage`, `update_stage`, `delete_stage`, `create_work_item`,
  `get_work_item`, `update_work_item`, `move_work_item`, `delete_work_item`,
  `start_work_item`, `list_deliveries`, `get_delivery`, `list_agents`, `create_agent`,
  `get_agent`, `update_agent`, `delete_agent`, `list_skills`, `create_skill`,
  `get_skill`, `read_skill_file`, `update_skill`, `delete_skill`, `list_triggers`,
  `create_trigger`, `get_trigger`, `update_trigger`, `delete_trigger`, `list_runs`,
  `get_run`, `open_workspace`, `close_workspace`, `list_workspace_files`,
  `read_workspace_file`, `write_workspace_file`, `delete_workspace_file`,
  `get_workspace_diff`, `run_workspace_check`, `publish_workspace`, `wait_for_attempt`,
  `search_personas`, `get_discovery`, `write_discovery`, `get_decision_inbox`,
  and `get_decision_history`
- **AND** the order is stable across calls

#### Scenario: Removed tools are not callable

- **WHEN** an MCP client calls a tool name outside that set
- **THEN** the response is a JSON-RPC error with code `-32602`

#### Scenario: Invite and token tools do not exist

- **WHEN** an MCP client calls `create_invite`, `accept_invite` or
  `create_token`
- **THEN** the response is a JSON-RPC error with code `-32602`

#### Scenario: Inventory matches across transports

- **WHEN** a client lists tools once over stdio and once over HTTP
- **THEN** both responses contain the same tool names, descriptions, titles,
  input schemas, output schemas, and annotations

#### Scenario: Approval is not exposed

- **WHEN** an MCP client calls `approve_discovery`
- **THEN** the response is a JSON-RPC error with code `-32602`

#### Scenario: Decision answers are not exposed

- **WHEN** an MCP client calls `answer_decision` or `answer_decisions`
- **THEN** the response is a JSON-RPC error with code `-32602`

### Requirement: create_project tool

`create_project` SHALL accept a required `org_id`, an optional `name`, and an
optional `repository_url`. The caller SHALL be a member of that org; a
non-member SHALL produce a tool error. It SHALL create a project with the same
identity, slug, repository, and deployment URL rules as the HTTP project
creation endpoint. It SHALL return the project JSON as text content, with
`repository_url` as the client-visible repository reference and never the
internal forge address.

#### Scenario: Create a project over MCP

- **WHEN** an MCP client calls `create_project` with
  `{"org_id":"<acme-id>","name":"Coffee Shop"}`
- **THEN** the result is not an error
- **AND** its text content is a project JSON object with slug `coffee-shop`, the
  org id, a UUID id, a client-visible repository URL, and the
  `/apps/acme/coffee-shop/` URL

#### Scenario: Invalid project arguments are tool errors

- **WHEN** an MCP client calls `create_project` without `org_id` or with a
  non-string `name`
- **THEN** the result has `isError` true and an error message

#### Scenario: A non-member cannot create

- **WHEN** an MCP client calls `create_project` for an org it does not belong to
- **THEN** the result has `isError` true

### Requirement: Project reading tools

`list_projects` SHALL accept a required `org_id` and SHALL return that org's
projects newest first. `get_project` SHALL accept exactly one of a project `id`
UUID or a pair of `org_id` and project `slug`, and SHALL return that project.
Supplying both forms, neither, an unknown slug, or an org the caller does not
belong to SHALL produce a tool error.

#### Scenario: List projects over MCP

- **WHEN** an MCP client calls `list_projects` with an org it belongs to
- **THEN** the result is not an error
- **AND** its text content is a JSON array of that org's projects with the
  newest first

#### Scenario: Get an unknown project

- **WHEN** an MCP client calls `get_project` with an id that does not exist
- **THEN** the result has `isError` true and a message naming the missing project

#### Scenario: Resolve a project by slug

- **WHEN** an MCP client calls `get_project` with
  `{"org_id":"<acme-id>","slug":"coffee-shop"}` for an existing project
- **THEN** the result is not an error and contains that project's UUID

#### Scenario: Reject ambiguous project lookup

- **WHEN** an MCP client calls `get_project` with both `id` and `slug`
- **THEN** the result has `isError` true and no project is returned

#### Scenario: A foreign org is a tool error

- **WHEN** an MCP client calls `list_projects` for an org it does not belong to
- **THEN** the result has `isError` true
- **AND** no project data is returned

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

### Requirement: Project management tools

`update_project` SHALL accept a project `id` and a non-empty `name` and return
the updated project. `delete_project` SHALL accept a project `id` and return the
soft-deleted project with a non-null `deleted_at`. `get_health` SHALL take no
arguments and return the same body as `GET /api/health`: `status`, the live
`projects` and `attempts` counts, and the build identity `version`, `commit`,
and `built_at`. Arguments outside each tool's schema SHALL produce an `isError`
result.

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
- **AND** its text content reports status `ok`, the live project and attempt
  counts, and the version, commit, and build time

#### Scenario: Read health over HTTP

- **WHEN** a client requests `GET /api/health`
- **THEN** the body has `status`, `projects`, `attempts`, `version`, `commit`,
  and `built_at`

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

### Requirement: Agent, skill, trigger, and run tools

The MCP surface SHALL expose the event-agent management operations from the
shared registry: `list_deliveries`, `get_delivery`, `list_agents`,
`create_agent`, `get_agent`, `update_agent`, `delete_agent`, `list_skills`,
`create_skill`, `get_skill`, `read_skill_file`, `update_skill`,
`delete_skill`, `list_triggers`,
`create_trigger`, `get_trigger`, `update_trigger`, `delete_trigger`, `list_runs`,
and `get_run`. Each SHALL accept the same arguments as its HTTP operation and
return the same JSON. Referenced agents, skills, and triggers SHALL NOT be
deleted while another definition references them.

#### Scenario: Manage agent definitions over MCP

- **WHEN** a client creates an agent, reads it, updates it, and deletes it
- **THEN** each result is not an error and carries the definition JSON
- **AND** deleting a referenced agent returns a tool error

#### Scenario: Read deliveries and runs over MCP

- **WHEN** a client calls `list_deliveries`, `get_delivery`, `list_runs`, or
  `get_run` for an existing record
- **THEN** the result is the same JSON as the HTTP endpoint

#### Scenario: Read a skill file over MCP

- **WHEN** a client calls `read_skill_file` for `workbench-factory` and
  `references/tools.md`
- **THEN** the result is the same JSON as the HTTP endpoint

### Requirement: Factory resources

The server SHALL declare the `resources` capability and expose factory state at
`workbench://` URIs. It SHALL list the roots `workbench://projects`,
`workbench://deliveries`, `workbench://agents`,
`workbench://triggers`, and `workbench://runs`, and SHALL publish templates for
`workbench://projects/{slug}`, `workbench://projects/{slug}/board`,
`workbench://projects/{slug}/attempts`, `workbench://attempts/{id}`,
`workbench://attempts/{id}/logs`, and one entity URI for deliveries, agents,
triggers, and runs. Skills SHALL be served only at `skill://` URIs. Reads SHALL return `application/json`, except
attempt logs which SHALL return `text/markdown`. Resource reads SHALL be
cache-scoped `private` and SHALL return error `-32602` for an unknown or
deleted resource.

#### Scenario: List resources and templates

- **WHEN** a client calls `resources/list` and `resources/templates/list`
- **THEN** the roots include `workbench://projects`
- **AND** the templates include `workbench://projects/{slug}/board`
- **AND** neither result lists a `workbench://skills` URI
- **AND** both results carry caching hints

#### Scenario: Read a project and its board

- **WHEN** a client reads `workbench://projects/{slug}` and its `/board`
- **THEN** the content is JSON with the project slug and the ordered board

#### Scenario: Read attempt logs as Markdown

- **WHEN** a client reads `workbench://attempts/{id}/logs`
- **THEN** the content type is `text/markdown`
- **AND** the text names the attempt stage and includes a Logs section

#### Scenario: Unknown resources are invalid params

- **WHEN** a client reads `workbench://projects/missing`
- **THEN** the response is error `-32602`

### Requirement: Workflow prompts

The server SHALL declare the `prompts` capability and SHALL expose
`ship_feature`, `fix_failed_attempt`, `triage_board`, and
`review_deployment`. `ship_feature` SHALL require `description` and accept an
optional `project_slug`; `fix_failed_attempt` SHALL require `attempt_id`;
`triage_board` and `review_deployment` SHALL require `project_slug`. Each
prompt SHALL return one user message that references the relevant tools and
`workbench://` resources. A missing required argument or an unknown prompt
SHALL return error `-32602`.

#### Scenario: List prompts

- **WHEN** a client calls `prompts/list`
- **THEN** the names include `ship_feature`, `fix_failed_attempt`,
  `triage_board`, and `review_deployment`
- **AND** each declares its arguments

#### Scenario: Render a prompt

- **WHEN** a client calls `prompts/get` for `ship_feature` with a description
  and project slug
- **THEN** the message mentions the description and
  `workbench://projects/{slug}`

#### Scenario: Reject a missing argument

- **WHEN** a client calls `prompts/get` for `ship_feature` without a description
- **THEN** the response is error `-32602`

### Requirement: Attempt tasks

The server SHALL advertise the `io.modelcontextprotocol/tasks` extension.
When a client declares the extension, `submit_attempt` and `start_work_item`
SHALL return a `CreateTaskResult` with `resultType: "task"` instead of a
completed tool result. The task SHALL poll the durable attempt, report the
current stage as its status message, and settle as `completed` with the
attempt JSON when the attempt is deployed, or as `failed` with the attempt
error when it fails. Task TTL SHALL be 24 hours and the suggested poll interval
1 second. `tasks/get` SHALL return the current task, `tasks/cancel` SHALL be
cooperative, and a client that does not declare the extension SHALL receive
the normal tool result. The task store SHALL be shared across stateless HTTP
requests; a process restart MAY lose open task handles while the attempt rows
remain durable. `wait_for_attempt` SHALL remain as the fallback for clients
without the extension.

#### Scenario: Submit an attempt as a task

- **WHEN** a client declaring the tasks extension calls `submit_attempt`
- **THEN** the result has `resultType` `"task"` and a `taskId`
- **AND** `tasks/get` reports status `working` or a terminal status

#### Scenario: Poll a task to completion

- **WHEN** the attempt reaches `deployed` and the client calls `tasks/get`
- **THEN** the task status is `completed`
- **AND** the task result contains the deployed attempt JSON

#### Scenario: Clients without the extension still work

- **WHEN** a client without the tasks extension calls `submit_attempt`
- **THEN** the result is the normal queued attempt JSON

### Requirement: Server Card and AI Catalog

The server SHALL publish a Server Card at `GET /mcp/server-card` with media type
`application/mcp-server-card+json`. The card SHALL include the Server Card
`$schema`, a reverse-DNS `name`, title, description, the display version,
repository, and a `streamable-http` remote whose absolute URL is derived from the request host and
`X-Forwarded-Proto` and whose `supportedProtocolVersions` is `["2026-07-28"]`.
The card SHALL NOT enumerate primitives. The response SHALL include
`Access-Control-Allow-Origin: *`, `Cache-Control: public, max-age=3600`, and an
`ETag`; a matching `If-None-Match` SHALL return `304`. The server SHALL also
serve `/.well-known/ai-catalog.json` linking to the card. Both endpoints SHALL
remain public when authentication is enabled. The ETag for each endpoint SHALL
be the display version in double quotes and SHALL change whenever the commit
changes.

#### Scenario: Fetch the server card

- **WHEN** a client requests `/mcp/server-card` with a host and forwarded scheme
- **THEN** the response is `200` with the card media type
- **AND** the remote URL is `https://<host>/mcp`
- **AND** the supported versions are `["2026-07-28"]`
- **AND** the card version is the display version

#### Scenario: Cache validation

- **WHEN** a client repeats the request with the returned `ETag`
- **THEN** the response is `304 Not Modified`

#### Scenario: Discovery catalog

- **WHEN** a client requests `/.well-known/ai-catalog.json`
- **THEN** the entry type is `application/mcp-server-card+json`
- **AND** its URL points at `/mcp/server-card`

### Requirement: Org tools

`create_org` SHALL accept an optional `name`, create the org, make the caller
its owner, and return the org JSON. `list_orgs` SHALL return the caller's orgs
newest first. `get_org` SHALL return one org the caller belongs to.

`update_org` SHALL accept `org_id` and a required `name` and SHALL require the
`admin` or `owner` role. `delete_org` SHALL accept `org_id`, require `owner`,
and refuse while the org holds a live project.

`list_members` SHALL return the org's memberships and SHALL require the `admin`
or `owner` role. `update_member` SHALL accept `org_id`, `subject` and `role` and
SHALL require `owner`. `remove_member` SHALL accept `org_id` and `subject`,
require `admin`, and refuse to remove an `owner` unless the caller is an
`owner`.

#### Scenario: Create an org over MCP

- **WHEN** an authenticated MCP client calls `create_org` with
  `{"name":"Acme"}`
- **THEN** the result is not an error and contains the org with slug `acme`
- **AND** the caller's membership is `owner`

#### Scenario: A non-member cannot read an org

- **WHEN** an MCP client calls `get_org` for an org it does not belong to
- **THEN** the result has `isError` true

#### Scenario: Only an owner changes a role

- **WHEN** an admin calls `update_member` to promote a member to `admin`
- **THEN** the result has `isError` true
- **AND** the role is unchanged

### Requirement: Discovery reading tools

`get_discovery` SHALL accept a project id and SHALL return the working set: the
roster with pinned versions, the live stories, the live jobs, a digest of the
working set, and the newest revision and newest approved revision summaries with
their counters.

`search_personas` SHALL require a project id and SHALL search only the persona
library in that project's organization. It SHALL accept an optional query and a
limit clamped to `1..=50`, and SHALL search by name and role. It SHALL return
archived personas only when asked for them explicitly.

#### Scenario: Read a project's working set

- **WHEN** an MCP client calls `get_discovery` for a project holding one persona
  and one story
- **THEN** the result is not an error and contains the roster, the story, the
  working-set digest, and the revision summaries

#### Scenario: Search the library

- **WHEN** an MCP client calls `search_personas` with `{"project_id":"<project-id>","query":"cafe"}`
- **THEN** the result lists org personas whose name or role matches, one entry
  per persona at its current version

#### Scenario: Unknown project

- **WHEN** an MCP client calls `get_discovery` with an unknown project id
- **THEN** the result has `isError` true and a message naming the missing
  project

### Requirement: Batched discovery writes

`write_discovery` SHALL accept a project id and an ordered `operations` array
using the same operation names and arguments as the HTTP batch. It SHALL apply
the batch atomically in one store transaction and return the number applied, the
working-set digest, and the resulting working set.

The tool SHALL be the assistant's only way to create, update or archive
discovery records. It SHALL NOT accept a partial success: on the first failing
operation the whole batch is rolled back, and the tool result has `isError` true
and an error naming the failed operation.

#### Scenario: The assistant records what it learned

- **WHEN** an MCP client calls `write_discovery` with `create_persona`,
  `attach_persona` and `create_story` in one batch
- **THEN** the result is not an error and reports three operations applied
- **AND** `get_discovery` returns the new persona, roster entry and story

#### Scenario: A failed operation writes nothing

- **WHEN** a batch creates a persona and then a story for a persona off the
  roster
- **THEN** the result has `isError` true
- **AND** the persona from the first operation does not exist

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

### Requirement: Skills extension

The server SHALL declare the `io.modelcontextprotocol/skills` extension with
directory reads. `skills/list` SHALL return every skill from the factory
catalog in catalog order, each at `skill://<name>/SKILL.md` with frontmatter
`name` and `description` and a manifest of every file: its
`skill://<name>/<path>` URI, `sha256:` digest, and size in bytes. `skills/get`
SHALL return the same entry for one skill URI and error `-32602` for an
unknown skill. `resources/read` of a skill file URI SHALL return the same text
and media type as `read_skill_file`. `resources/directory/read` SHALL list the
direct children of `skill://<name>/` and its subdirectories, marking
directories `inode/directory`. `skills/list`, `skills/get`, and skill reads
SHALL carry `ttlMs` and cache scope `private`.

#### Scenario: List skills

- **WHEN** a client calls `skills/list`
- **THEN** the first skill is `skill://workbench-factory/SKILL.md`
- **AND** stored skills follow with their own URIs

#### Scenario: Read a skill file and verify it

- **WHEN** a client calls `skills/get` for `shipping-attempts` and reads each
  manifest URI
- **THEN** each file's size and digest match the manifest entry

#### Scenario: Browse a skill directory

- **WHEN** a client reads the directory `skill://shipping-attempts/`
- **THEN** the children include `SKILL.md` and the directory `references/`

#### Scenario: Unknown skill

- **WHEN** a client calls `skills/get` for `skill://missing/SKILL.md`
- **THEN** the response is error `-32602`

### Requirement: Instructions carry the factory guidance

The `server/discover` instructions SHALL be the shared factory guidance, the
same text the console operator receives, so they name `create_project`,
`submit_attempt`, `wait_for_attempt`, and `skill://workbench-factory/SKILL.md`.
Each workflow prompt SHALL name the built-in skill for its workflow.

#### Scenario: Discover the guidance

- **WHEN** a client calls `server/discover`
- **THEN** the instructions equal the console operator's guidance text

### Requirement: Build identity

The server SHALL know the version, commit, and build time it was built from.
The commit and build time come from the `GIT_SHA` and `BUILD_TIME` build
arguments and SHALL be `unknown` when they are absent or empty. The display
version SHALL be `<crate version>+<first 7 characters of the commit>`, or the
plain crate version when the commit is `unknown`. MCP `server_info` and the
`/mcp/server-card` `version` SHALL report the display version. The `ETag` of the
Server Card and AI Catalog SHALL be the display version in double quotes, so it
changes whenever the commit does.

#### Scenario: The ETag follows the commit

- **WHEN** two builds differ only in their commit
- **THEN** their display versions and ETags differ

#### Scenario: A local build reports unknown

- **WHEN** the server is built without `GIT_SHA` or `BUILD_TIME`
- **THEN** its commit and build time are `unknown`
- **AND** its display version is the plain crate version

### Requirement: MCP can read effective workflow gates

The MCP surface SHALL expose a `get_workflow_gates` read operation through the shared registry. It SHALL return a project's org policy, project overrides, locks, and effective settings after actor-resolved membership checks. MCP SHALL NOT expose policy updates or decision answers.

#### Scenario: Read project gate configuration through MCP
- **WHEN** an org member calls `get_workflow_gates` for a project in that org
- **THEN** the tool returns the same effective gate settings as HTTP

#### Scenario: Hide foreign project gate configuration
- **WHEN** a caller requests gates for a project outside their org
- **THEN** the tool returns an error and no configuration data

#### Scenario: MCP cannot change or answer gates
- **WHEN** an MCP client invokes a workflow policy update or decision answer operation
- **THEN** the operation is absent from the MCP tool inventory

### Requirement: Read customer sheet and intake status through MCP

The authenticated MCP registry SHALL expose read-only operations for customer sheets and intake status. Reads SHALL use the transport actor's org membership and SHALL return `404` for a foreign project or sheet. Responses SHALL omit signed link credentials and uploaded file contents.

#### Scenario: Read a project customer sheet
- **WHEN** an org member reads a sheet through MCP
- **THEN** the result includes captured questions, language, expiry, and answer state without a link token

#### Scenario: Read intake status
- **WHEN** an org member reads project intake status through MCP
- **THEN** the result includes header, row count, digest, and data-gap decision ids without uploaded data

#### Scenario: Hide a foreign project
- **WHEN** an MCP actor reads a sheet or intake result from another org
- **THEN** the operation returns not found and includes no customer data

### Requirement: Keep customer writes outside MCP

The MCP registry SHALL NOT expose customer answer, link issuance, link revocation, or CSV upload operations.

#### Scenario: Customer answer tools are absent
- **WHEN** the server lists its MCP tools
- **THEN** no customer answer, link-management, or upload operation appears
