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
deletes an agent, skill, or trigger, plus delivery and run reads. Webhook ingress
routes are not factory operations and SHALL NOT appear in the registry.

Several operations MAY share one MCP tool name: `write_discovery` is one tool
that dispatches the entity operations registered against it. An operation with
no MCP tool name is HTTP-only, and an operation with no HTTP method and path is
MCP-only.

#### Scenario: Registry entry exists for each management operation

- **WHEN** a client reads `/openapi.json`
- **THEN** the document contains operations for project management, attempt
  submission and reading, health, agent management, skill management, trigger
  management, delivery reads, and run reads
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

- **WHEN** an operation exists on only one surface, such as `wait_for_attempt`
  or discovery approval
- **THEN** the registry marks the missing surface as absent
- **AND** the contract test accepts it because it is declared, not accidental

### Requirement: Schema accuracy

The schemas in the registry SHALL describe the JSON actually returned by the
HTTP API and MCP tools. A project result SHALL describe `id`, `slug`, `name`,
`repository_url`, `url`, `created_at`, `updated_at`, and `deleted_at`. An attempt
result SHALL describe `id`, `project_id`, `name`, `prompt`, `stage`, `logs`,
`error`, `deployment`, `discovery_revision`, `created_at`, and `updated_at`. An
agent result SHALL describe `name`, `description`, `system_prompt`, `tools`,
`skills`, `max_turns`, `created_at`, and `updated_at`. A skill result SHALL
describe `name`, `description`, `body`, `created_at`, and `updated_at`. A
trigger result SHALL describe `id`, `name`, `agent`, `provider`, `event`,
`actions`, `repositories`, `prompt`, `enabled`, `created_at`, and `updated_at`.
A delivery result SHALL describe `id`, `provider`, `provider_delivery_id`,
`event`, `action`, `repository`, `number`, `actor`, `status`, `reason`, `run_id`,
and `received_at`. A run result SHALL describe `id`, `delivery_id`, `agent`,
`trigger`, `status`, `repository`, `number`, `head_sha`, `prompt`, `logs`,
`output`, `error`, `created_at`, and `updated_at`. A persona result SHALL
describe `id`, `org_id`, `name`, `role`, `goals`, `pains`, `constraints`,
`origin`, `version`, `created_by`, `updated_by`, `archived_at`,
`created_at`, and `updated_at`. A discovery revision result SHALL describe
`project_id`, `counter`, `digest`, `snapshot`, `persona_versions`, `created_by`,
`approved_by`, `approved_at`, and `created_at`.

#### Scenario: Project schema matches the payload

- **WHEN** a client creates a project and compares the response keys with the
  project schema
- **THEN** every key in the schema exists in the response
- **AND** `deleted_at` is present and null for a live project

#### Scenario: Attempt schema matches the payload

- **WHEN** a client submits an attempt and compares the response keys with the
  attempt schema
- **THEN** every key in the schema exists in the response
- **AND** `error` and `deployment` are present and null while queued
- **AND** `discovery_revision` is present

#### Scenario: Event schemas match their payloads

- **WHEN** a client creates an agent, skill, and trigger, reads a delivery, and
  reads a run, then compares each response with its registry schema
- **THEN** every key in each schema exists in the corresponding response
- **AND** optional fields such as `run_id`, `output`, and `error` are present and
  null or populated consistently

#### Scenario: Discovery schemas match their payloads

- **WHEN** a client creates a persona and approves a discovery revision
- **THEN** every key in the persona schema exists in the persona response
- **AND** every key in the revision schema exists in the revision response

## ADDED Requirements

### Requirement: Discovery operations in the registry

The registry SHALL include every discovery operation. The entity operations
SHALL be HTTP-only. Three tools SHALL carry MCP names: `get_discovery`,
`search_personas` and `write_discovery`. Approval SHALL be an HTTP-only
operation with no tool name.

`write_discovery` SHALL map to `POST /api/projects/:id/discovery/operations` and
to the entity operations it dispatches. `get_discovery` SHALL map to
`GET /api/projects/:id/discovery`, and `search_personas` to
`GET /api/orgs/:org_id/personas`.

`GET /openapi.json` SHALL contain every discovery path and its schemas.

#### Scenario: OpenAPI documents discovery

- **WHEN** a client reads `/openapi.json`
- **THEN** `paths` contains `/api/orgs/{org_id}/personas` and
  `/api/projects/{id}/discovery/revisions`
- **AND** the batch operation appears at
  `/api/projects/{id}/discovery/operations`

#### Scenario: Approval is not a tool

- **WHEN** MCP lists tools
- **THEN** `approve_discovery` is absent
- **AND** `POST /api/projects/{id}/discovery/revisions` is present in the
  OpenAPI document
