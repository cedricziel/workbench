# Spec Delta

## MODIFIED Requirements

### Requirement: Project-first tool inventory

The MCP `tools/list` response SHALL expose exactly these tools:
`get_health`, `create_project`, `list_projects`, `get_project`,
`update_project`, `delete_project`, `submit_attempt`, `list_attempts`,
`get_attempt`, `get_overview`, `get_board`, `create_stage`, `update_stage`,
`delete_stage`, `create_work_item`, `get_work_item`, `update_work_item`,
`move_work_item`, `delete_work_item`, `start_work_item`, `list_deliveries`,
`get_delivery`, `list_agents`, `create_agent`, `get_agent`, `update_agent`,
`delete_agent`, `list_skills`, `create_skill`, `get_skill`, `update_skill`,
`delete_skill`, `list_triggers`, `create_trigger`, `get_trigger`,
`update_trigger`, `delete_trigger`, `list_runs`, `get_run`, and
`wait_for_attempt`. No job-shaped or legacy tool names SHALL be advertised, and
no webhook tool SHALL exist. The inventory SHALL be generated from the shared
operation registry, with `wait_for_attempt` as the only tool that has no HTTP
counterpart. The same inventory SHALL be returned over every transport.

#### Scenario: Tool list is project-first

- **WHEN** an MCP client calls `tools/list`
- **THEN** the returned tool names are the forty names above
- **AND** no webhook ingress tool is present

#### Scenario: Removed tools are not callable

- **WHEN** an MCP client calls a tool name outside that set
- **THEN** the response is a JSON-RPC error with code `-32602`

#### Scenario: Inventory matches across transports

- **WHEN** a client lists tools once over stdio and once over HTTP
- **THEN** both responses contain the same tool names, descriptions, and input
  schemas

### Requirement: Tool annotations

`tools/list` SHALL advertise `readOnlyHint` true for every `list_*` and `get_*`
tool, `wait_for_attempt`, and `get_health`, and false for every `create_*`,
`update_*`, and `delete_*` tool and `submit_attempt`. Every tool SHALL advertise
`openWorldHint` false and `destructiveHint` false.

#### Scenario: Write tools are marked

- **WHEN** a client lists tools
- **THEN** `create_project`, `update_project`, `delete_project`,
  `submit_attempt`, and every agent, skill, and trigger create, update, or
  delete tool has `readOnlyHint` false
- **AND** every read tool has `readOnlyHint` true

## ADDED Requirements

### Requirement: Agent and skill tools

`list_agents` SHALL take no arguments and return agents newest first.
`create_agent` SHALL accept `name`, `description`, `system_prompt`, `tools`,
`skills`, and an optional `max_turns`, and return the created agent.
`get_agent` SHALL accept `name` and return that agent. `update_agent` SHALL
accept `name` and optional mutable fields and return the updated agent.
`delete_agent` SHALL accept `name` and return the deleted agent.

`list_skills` SHALL take no arguments. `create_skill` SHALL accept `name`,
`description`, and `body`. `get_skill` SHALL accept `name`. `update_skill` SHALL
accept `name` and optional mutable fields. `delete_skill` SHALL accept `name`.
Unknown names SHALL produce an `isError` result; a skill referenced by an agent
SHALL NOT be deleted.

#### Scenario: Create an agent over MCP

- **WHEN** an MCP client calls `create_agent` with a valid definition
- **THEN** the result is not an error
- **AND** its structured content is the agent with the same name and tool list

#### Scenario: Create a skill over MCP

- **WHEN** an MCP client calls `create_skill` with a valid body
- **THEN** the result is not an error
- **AND** `list_skills` includes it

#### Scenario: Delete a referenced skill over MCP

- **WHEN** an MCP client calls `delete_skill` for a skill an agent references
- **THEN** the result has `isError` true
- **AND** the skill still exists

### Requirement: Trigger tools

`list_triggers` SHALL take no arguments and return triggers newest first.
`create_trigger` SHALL accept `name`, `agent`, `provider`, `event`, `actions`,
an optional `repositories` list, `prompt`, and an optional `enabled` flag.
`get_trigger` SHALL accept `id`. `update_trigger` SHALL accept `id` and optional
mutable fields. `delete_trigger` SHALL accept `id`. An invalid provider, event,
placeholder, repository pattern, or unknown agent SHALL produce an `isError`
result.

#### Scenario: Create a trigger over MCP

- **WHEN** an MCP client calls `create_trigger` with a valid agent, provider,
  event, and prompt
- **THEN** the result is not an error
- **AND** its structured content contains a UUID id and the enabled flag

#### Scenario: Reject an unknown placeholder over MCP

- **WHEN** an MCP client calls `create_trigger` with `{{secret}}` in the prompt
- **THEN** the result has `isError` true
- **AND** its message names the placeholder

### Requirement: Delivery and run read tools

`list_deliveries` SHALL take no arguments and return deliveries newest first
with id, provider delivery id, provider, event, action, repository, status,
reason, run id, and received time. `get_delivery` SHALL accept `id` and return
one delivery. `list_runs` SHALL take no arguments and return runs newest first.
`get_run` SHALL accept `id` and return one run with logs and output. Unknown ids
SHALL produce an `isError` result. There SHALL be no MCP tool that starts or
retries a run.

#### Scenario: Read a delivery over MCP

- **WHEN** an MCP client calls `get_delivery` with an id recorded by a webhook
  delivery
- **THEN** the result is not an error
- **AND** its structured content reports the provider, event, and status

#### Scenario: Read a run over MCP

- **WHEN** an MCP client calls `get_run` with an existing run id
- **THEN** the result is not an error
- **AND** its structured content contains the status, logs, and output

#### Scenario: No run starter tool

- **WHEN** an MCP client lists tools
- **THEN** no tool creates a run from arbitrary arguments
- **AND** calling an invented `start_run` returns `-32602`
