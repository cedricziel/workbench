# Spec Delta

## MODIFIED Requirements

### Requirement: Shared operation registry

The system SHALL maintain one registry of factory operations. Each entry SHALL
have a stable kebab-case operation id, a human-readable description, a JSON
input schema, a JSON success schema, the success status codes it can return, and
a read-only flag. Each entry SHALL also carry an optional HTTP method and path
and an optional MCP tool name, and at least one of the two SHALL be present.

The registry SHALL include every operation that creates, reads, renames, deletes,
or builds a project, and every operation that creates, reads, updates, or
deletes an agent, skill, or trigger, plus delivery and run reads, and every org,
membership, invite and token operation. Webhook ingress routes are not factory
operations and SHALL NOT appear in the registry.

An operation with no MCP tool name is HTTP-only, and an operation with no HTTP
method and path is MCP-only.

#### Scenario: Registry entry exists for each management operation

- **WHEN** a client reads `/openapi.json`
- **THEN** the document contains operations for project management, attempt
  submission and reading, health, agent management, skill management, trigger
  management, delivery reads, run reads, and org management
- **AND** each operation has a non-empty id, description, and request or
  response schema as appropriate

#### Scenario: Adding an operation requires one registry entry

- **WHEN** an operation is added to the registry
- **THEN** it appears in `/openapi.json` when it declares an HTTP method and in
  the MCP `tools/list` response when it declares a tool name
- **AND** no second list of endpoints or tools is edited

#### Scenario: Ingress routes stay outside the registry

- **WHEN** a client reads `/openapi.json`
- **THEN** it contains no `/webhooks/*` path
- **AND** the MCP tool inventory contains no webhook tool

### Requirement: HTTP and MCP surface parity

Every registry operation SHALL be reachable on at least one surface. An
operation that declares an HTTP method and path SHALL respond there. An
operation that declares an MCP tool name SHALL be callable under that name. The
MCP `tools/list` inventory SHALL contain every distinct tool name in the
registry and nothing else, and the OpenAPI document SHALL list every operation
that declares an HTTP method and path.

A contract test SHALL fail when an operation names a tool absent from the
inventory, when an inventory tool maps to no operation, or when a one-sided
operation does not declare the missing surface.

#### Scenario: Every tool has an HTTP operation

- **WHEN** an MCP client lists tools
- **THEN** every returned tool name maps to at least one registry operation
- **AND** that operation responds on the surface it declares, or is marked as
  having no HTTP counterpart

#### Scenario: Every HTTP operation is documented

- **WHEN** the contract test walks the registry
- **THEN** each operation's method and path appears in `/openapi.json`

#### Scenario: One-sided operations are declared

- **WHEN** an operation exists on only one surface, such as token creation or
  `wait_for_attempt`
- **THEN** the registry marks the missing surface as absent
- **AND** the contract test accepts it because it is declared, not accidental

## ADDED Requirements

### Requirement: Org operations in the registry

The registry SHALL include the org operations. These SHALL carry both surfaces:
`create_org`, `list_orgs`, `get_org`, `update_org`, `delete_org`,
`list_members`, `update_member`, `remove_member`.

These SHALL be HTTP-only: `create_invite`, `list_invites`, `delete_invite`,
`accept_invite`, `create_token`, `list_tokens`, `delete_token`.

`GET /openapi.json` SHALL contain every org path and its schemas.

#### Scenario: Org operations are documented

- **WHEN** a client reads `/openapi.json`
- **THEN** `paths` contains `/api/orgs`, `/api/orgs/{org_id}` and
  `/api/orgs/{org_id}/members/{subject}`
- **AND** `/api/tokens` is present

#### Scenario: Console-only operations stay off MCP

- **WHEN** MCP lists tools
- **THEN** `create_token`, `create_invite` and `accept_invite` are absent
- **AND** `list_orgs` and `list_members` are present
