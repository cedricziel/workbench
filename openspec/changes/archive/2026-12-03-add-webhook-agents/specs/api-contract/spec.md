# Spec Delta

## MODIFIED Requirements

### Requirement: Shared operation registry

The system SHALL maintain one registry of factory operations. Each entry SHALL
have a stable kebab-case operation id, an HTTP method and path, an MCP tool name,
a human-readable description, a JSON input schema, a JSON success schema, and a
read-only flag. The registry SHALL include every operation that creates, reads,
renames, deletes, or builds a project, and every operation that creates, reads,
updates, or deletes an agent, skill, or trigger, plus delivery and run reads.
Webhook ingress routes are not factory operations and SHALL NOT appear in the
registry.

#### Scenario: Registry entry exists for each management operation

- **WHEN** a client reads `/openapi.json`
- **THEN** the document contains operations for project management, attempt
  submission and reading, health, agent management, skill management, trigger
  management, delivery reads, and run reads
- **AND** each operation has a non-empty id, description, and request or
  response schema as appropriate

#### Scenario: Adding an operation requires one registry entry

- **WHEN** an operation is added to the registry
- **THEN** it appears in `/openapi.json` and in the MCP `tools/list` response
  without editing a second list of endpoints or tools

#### Scenario: Ingress routes stay outside the registry

- **WHEN** a client reads `/openapi.json`
- **THEN** it contains no `/webhooks/*` path
- **AND** the MCP tool inventory contains no webhook tool

### Requirement: Schema accuracy

The schemas in the registry SHALL describe the JSON actually returned by the
HTTP API and MCP tools. A project result SHALL describe `id`, `slug`, `name`,
`repository_url`, `url`, `created_at`, `updated_at`, and `deleted_at`. An attempt
result SHALL describe `id`, `project_id`, `name`, `prompt`, `stage`, `logs`,
`error`, `deployment`, `created_at`, and `updated_at`. An agent result SHALL
describe `name`, `description`, `system_prompt`, `tools`, `skills`, `max_turns`,
`created_at`, and `updated_at`. A skill result SHALL describe `name`,
`description`, `body`, `created_at`, and `updated_at`. A trigger result SHALL
describe `id`, `name`, `agent`, `provider`, `event`, `actions`, `repositories`,
`prompt`, `enabled`, `created_at`, and `updated_at`. A delivery result SHALL describe
`id`, `provider`, `provider_delivery_id`, `event`, `action`, `repository`,
`number`, `actor`, `status`, `reason`, `run_id`, and `received_at`. A run result
SHALL describe `id`, `delivery_id`, `agent`, `trigger`, `status`, `repository`,
`number`, `head_sha`, `prompt`, `logs`, `output`, `error`, `created_at`, and
`updated_at`.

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

#### Scenario: Event schemas match their payloads

- **WHEN** a client creates an agent, skill, and trigger, reads a delivery, and
  reads a run, then compares each response with its registry schema
- **THEN** every key in each schema exists in the corresponding response
- **AND** optional fields such as `run_id`, `output`, and `error` are present and
  null or populated consistently
