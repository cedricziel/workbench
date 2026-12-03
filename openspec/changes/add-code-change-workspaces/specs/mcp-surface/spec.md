# Spec Delta

## MODIFIED Requirements

### Requirement: Project-first tool inventory

The MCP `tools/list` response SHALL expose exactly these tools:
`create_project`, `list_projects`, `get_project`, `update_project`,
`delete_project`, `submit_attempt`, `list_attempts`, `get_attempt`,
`wait_for_attempt`, `get_health`, `get_overview`, `get_board`, `create_stage`,
`update_stage`, `delete_stage`, `create_work_item`, `get_work_item`,
`update_work_item`, `move_work_item`, `delete_work_item`, `start_work_item`,
`open_workspace`, `close_workspace`, `list_workspace_files`,
`read_workspace_file`, `write_workspace_file`, `delete_workspace_file`,
`get_workspace_diff`, `run_workspace_check`, and `publish_workspace`.
No job-shaped or legacy tool names SHALL be advertised. The inventory SHALL be
generated from the shared operation registry, with `wait_for_attempt` as the
only tool that has no HTTP counterpart. The same inventory SHALL be returned
over every transport.

#### Scenario: Tool list is project-first

- **WHEN** an MCP client calls `tools/list`
- **THEN** the returned tool names are the twenty-one project, attempt, board,
  and overview tools plus the nine workspace tools
- **AND** no other tool names are returned

#### Scenario: Removed tools are not callable

- **WHEN** an MCP client calls a tool name outside that set
- **THEN** the response is a JSON-RPC error with code `-32602`

#### Scenario: Inventory matches across transports

- **WHEN** a client lists tools once over stdio and once over HTTP
- **THEN** both responses contain the same tool names, descriptions, and input
  schemas

### Requirement: create_project tool

`create_project` SHALL accept an optional `name` string and an optional
`repository_url` string, and SHALL create a project with the same identity,
slug, repository, origin, and deployment URL rules as the HTTP project creation
endpoint. It SHALL return the project JSON as text content.

#### Scenario: Create a project over MCP

- **WHEN** an MCP client calls `create_project` with `{"name":"Coffee Shop"}`
- **THEN** the result is not an error
- **AND** its text content is a project JSON object with slug `coffee-shop`, a
  UUID id, a repository URL, `repository_origin` `managed`, and the
  `/apps/projects/coffee-shop/` URL

#### Scenario: Attach a repository over MCP

- **WHEN** an MCP client calls `create_project` with a valid `repository_url`
- **THEN** the result is not an error
- **AND** its text content reports that exact repository URL and
  `repository_origin` `attached`

#### Scenario: Invalid project arguments are tool errors

- **WHEN** an MCP client calls `create_project` with a non-string `name` or a
  repository URL the active adapter rejects
- **THEN** the result has `isError` true and an error message
