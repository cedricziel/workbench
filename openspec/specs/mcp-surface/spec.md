# mcp-surface Specification

## Purpose
Defines the project-first MCP surface: tools to create and read projects, start
and inspect attempts, and the unchanged JSON-RPC stdio transport contract.

## Requirements

### Requirement: Project-first tool inventory

The MCP `tools/list` response SHALL expose exactly these tools:
`create_project`, `list_projects`, `get_project`, `submit_attempt`,
`list_attempts`, and `get_attempt`. No job-shaped or legacy tool names SHALL be
advertised.

#### Scenario: Tool list is project-first

- **WHEN** an MCP client calls `tools/list`
- **THEN** the returned tool names are `create_project`, `list_projects`,
  `get_project`, `submit_attempt`, `list_attempts`, and `get_attempt`

#### Scenario: Removed tools are not callable

- **WHEN** an MCP client calls a tool name outside that set
- **THEN** the response is a JSON-RPC error with code `-32602`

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
accept a required project `id` and return that project.

#### Scenario: List projects over MCP

- **WHEN** an MCP client calls `list_projects`
- **THEN** the result is not an error
- **AND** its text content is a JSON array of projects with the newest first

#### Scenario: Get an unknown project

- **WHEN** an MCP client calls `get_project` with an id that does not exist
- **THEN** the result has `isError` true and a message naming the missing project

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

The MCP server SHALL keep line-delimited JSON-RPC 2.0 over stdio, SHALL keep
logs on stderr, SHALL answer `initialize`, `ping`, `tools/list`, and
`tools/call`, and SHALL NOT answer notifications.

#### Scenario: Initialize and notifications

- **WHEN** an MCP client sends `initialize`
- **THEN** the response reports server name `workbench` and a tools capability
- **WHEN** the client then sends a notification without an id
- **THEN** no response is written for the notification

#### Scenario: Stdout stays protocol-clean

- **WHEN** the MCP server runs with logging enabled
- **THEN** every line on stdout is a JSON-RPC message
- **AND** log output appears on stderr
