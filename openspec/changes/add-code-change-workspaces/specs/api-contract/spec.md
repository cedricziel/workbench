# Spec Delta

## MODIFIED Requirements

### Requirement: Shared operation registry

The system SHALL maintain one registry of factory operations. Each entry SHALL
have a stable kebab-case operation id, an HTTP method and path, an MCP tool name,
a human-readable description, a JSON input schema, a JSON success schema, and a
read-only flag. The registry SHALL include every operation that creates, reads,
renames, deletes, or builds a project, and every operation that manages a code
workspace.

#### Scenario: Registry entry exists for each management operation

- **WHEN** a client reads `/openapi.json`
- **THEN** the document contains operations for project creation, listing,
  reading, renaming, deleting, attempt submission, attempt listing, attempt
  reading, health, and workspace management
- **AND** each operation has a non-empty id, description, and request or
  response schema as appropriate

#### Scenario: Adding an operation requires one registry entry

- **WHEN** an operation is added to the registry
- **THEN** it appears in `/openapi.json` and in the MCP `tools/list` response
  without editing a second list of endpoints or tools

### Requirement: Schema accuracy

The schemas in the registry SHALL describe the JSON actually returned by the
HTTP API and MCP tools. A project result SHALL describe `id`, `slug`, `name`,
`repository_url`, `repository_origin`, `url`, `created_at`, `updated_at`, and
`deleted_at`. An attempt result SHALL describe `id`, `project_id`, `name`,
`prompt`, `stage`, `logs`, `error`, `deployment`, `created_at`, and `updated_at`.
A workspace result SHALL describe `id`, `thread_id`, `project_id`, `base_sha`,
`branch`, `pull_request_url`, `status`, `created_at`, and `updated_at`.

#### Scenario: Project schema matches the payload

- **WHEN** a client creates a project and compares the response keys with the
  project schema
- **THEN** every key in the schema exists in the response
- **AND** `deleted_at` is present and null for a live project
- **AND** `repository_origin` is present

#### Scenario: Attempt schema matches the payload

- **WHEN** a client submits an attempt and compares the response keys with the
  attempt schema
- **THEN** every key in the schema exists in the response
- **AND** `error` and `deployment` are present and null while queued

#### Scenario: Workspace schema matches the payload

- **WHEN** a client opens a workspace and compares the response keys with the
  workspace schema
- **THEN** every key in the schema exists in the response
- **AND** `branch` and `pull_request_url` are present and null before publishing

## ADDED Requirements

### Requirement: Workspace operations join the shared registry

Every workspace operation SHALL have one entry in the shared operation registry
with a stable operation id, HTTP method and path, MCP tool name, description,
request schema where applicable, response schema, and read-only flag. The
operations SHALL be:

- `open_workspace` — `POST /api/workspaces`;
- `close_workspace` — `DELETE /api/workspaces/{id}`;
- `list_workspace_files` — `GET /api/workspaces/{id}/files`;
- `read_workspace_file` — `GET /api/workspaces/{id}/file`;
- `write_workspace_file` — `PUT /api/workspaces/{id}/file`;
- `delete_workspace_file` — `DELETE /api/workspaces/{id}/file`;
- `get_workspace_diff` — `GET /api/workspaces/{id}/diff`;
- `run_workspace_check` — `POST /api/workspaces/{id}/checks`;
- `publish_workspace` — `POST /api/workspaces/{id}/publish`.

Each operation SHALL appear in `/openapi.json` and in the MCP `tools/list`
inventory, and SHALL answer on its HTTP route.

#### Scenario: Workspace operations are documented

- **WHEN** a client reads `/openapi.json`
- **THEN** the document contains all nine workspace paths
- **AND** each declares its request or response schema

#### Scenario: Workspace tools exist over both surfaces

- **WHEN** an MCP client lists tools
- **THEN** the workspace tool names map to the documented HTTP operations
- **AND** each HTTP route responds rather than returning `404` or `405`

#### Scenario: Reads are marked read-only

- **WHEN** the registry is read
- **THEN** listing, reading, and diffing a workspace are marked read-only
- **AND** opening, closing, writing, deleting, checking, and publishing are not
