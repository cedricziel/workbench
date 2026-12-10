# Spec Delta

## MODIFIED Requirements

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
