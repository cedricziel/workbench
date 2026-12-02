# Spec Delta

## MODIFIED Requirements

### Requirement: Project-first tool inventory

The MCP `tools/list` response SHALL expose exactly these tools:
`create_project`, `list_projects`, `get_project`, `update_project`,
`delete_project`, `submit_attempt`, `list_attempts`, `get_attempt`,
`wait_for_attempt`, and `get_health`. No job-shaped or legacy tool names SHALL
be advertised. The inventory SHALL be generated from the shared operation
registry, with `wait_for_attempt` as the only tool that has no HTTP counterpart.

#### Scenario: Tool list is project-first

- **WHEN** an MCP client calls `tools/list`
- **THEN** the returned tool names are `create_project`, `list_projects`,
  `get_project`, `update_project`, `delete_project`, `submit_attempt`,
  `list_attempts`, `get_attempt`, `wait_for_attempt`, and `get_health`

#### Scenario: Removed tools are not callable

- **WHEN** an MCP client calls a tool name outside that set
- **THEN** the response is a JSON-RPC error with code `-32602`

## ADDED Requirements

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
