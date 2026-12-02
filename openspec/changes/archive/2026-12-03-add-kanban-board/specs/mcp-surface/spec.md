# Spec Delta

## MODIFIED Requirements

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

## ADDED Requirements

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
