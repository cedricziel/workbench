# Spec Delta

## MODIFIED Requirements

### Requirement: Project-first tool inventory

The MCP `tools/list` response SHALL expose exactly these 61 tools:
`get_health`, `create_org`, `list_orgs`, `get_org`, `update_org`, `delete_org`,
`list_members`, `update_member`, `remove_member`, `create_project`, `list_projects`,
`get_project`, `update_project`, `delete_project`, `submit_attempt`, `list_attempts`,
`get_attempt`, `get_overview`, `get_board`, `create_stage`, `update_stage`,
`delete_stage`, `create_work_item`, `get_work_item`, `update_work_item`,
`move_work_item`, `delete_work_item`, `start_work_item`, `list_deliveries`,
`get_delivery`, `list_agents`, `create_agent`, `get_agent`, `update_agent`,
`delete_agent`, `list_skills`, `create_skill`, `get_skill`, `read_skill_file`,
`update_skill`, `delete_skill`, `list_triggers`, `create_trigger`, `get_trigger`,
`update_trigger`, `delete_trigger`, `list_runs`, `get_run`, `open_workspace`,
`close_workspace`, `list_workspace_files`, `read_workspace_file`, `write_workspace_file`,
`delete_workspace_file`, `get_workspace_diff`, `run_workspace_check`,
`publish_workspace`, `wait_for_attempt`, `search_personas`, `get_discovery`,
and `write_discovery`.
No job-shaped or legacy tool names SHALL be advertised. The inventory SHALL be
generated from the shared operation registry, with `wait_for_attempt` as the
only tool that has no HTTP counterpart. The same inventory SHALL be returned
over every transport, in a deterministic order that does not change while the
registry is unchanged.

Discovery approval SHALL NOT be a tool. It is an HTTP operation performed by a
person, never by the assistant.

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
  `search_personas`, `get_discovery`, and `write_discovery`.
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

## ADDED Requirements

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
