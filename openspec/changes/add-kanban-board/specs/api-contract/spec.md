# Spec Delta

## ADDED Requirements

### Requirement: Board operations join the shared registry

Every board and overview operation SHALL have one entry in the shared operation
registry, with a stable operation id, HTTP method and path, MCP tool name,
description, request schema where applicable, response schema, and read-only
flag. The operations SHALL be:

- `get_overview` — `GET /api/overview`;
- `get_board` — `GET /api/projects/{id}/board`;
- `create_stage` — `POST /api/projects/{id}/stages`;
- `update_stage` — `PATCH /api/projects/{id}/stages/{stage_id}`;
- `delete_stage` — `DELETE /api/projects/{id}/stages/{stage_id}`;
- `create_work_item` — `POST /api/projects/{id}/work-items`;
- `get_work_item` — `GET /api/projects/{id}/work-items/{item_id}`;
- `update_work_item` — `PATCH /api/projects/{id}/work-items/{item_id}`;
- `move_work_item` — `POST /api/projects/{id}/work-items/{item_id}/move`;
- `delete_work_item` — `DELETE /api/projects/{id}/work-items/{item_id}`;
- `start_work_item` — `POST /api/projects/{id}/work-items/{item_id}/start`.

Each operation SHALL appear in `/openapi.json` and in the MCP `tools/list`
inventory, and SHALL answer on its HTTP route.

#### Scenario: Board operations are documented

- **WHEN** a client reads `/openapi.json`
- **THEN** every board operation appears under its method and path
- **AND** each declares its request or response schema and path parameters

#### Scenario: Board tools are listed

- **WHEN** an MCP client calls `tools/list`
- **THEN** every board operation's tool name is present
- **AND** its input schema matches the registry entry

#### Scenario: Contract test covers the board

- **WHEN** the contract test walks the registry
- **THEN** every board operation answers over HTTP and is present in MCP and
  OpenAPI
- **AND** no board tool is MCP-only

### Requirement: Board and attempt schemas match their payloads

The registry SHALL define schemas for the board, stages, work items, work-item
detail, and overview, and those schemas SHALL describe the JSON actually
returned. The attempt schema SHALL gain `work_item_id` and `origin_stage_id`,
each nullable.

#### Scenario: Board payload matches its schema

- **WHEN** a client reads a board and compares it with the board schema
- **THEN** every required schema key exists in the payload
- **AND** stage and item ordering is represented in the payload

#### Scenario: Linked attempt matches its schema

- **WHEN** a client reads an attempt started from a work item
- **THEN** `work_item_id` and `origin_stage_id` are present and non-null
- **WHEN** a client reads an unlinked attempt
- **THEN** both fields are present and null
