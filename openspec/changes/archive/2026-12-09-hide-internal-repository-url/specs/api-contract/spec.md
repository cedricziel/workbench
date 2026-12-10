## MODIFIED Requirements

### Requirement: Schema accuracy

The schemas in the registry SHALL describe the JSON actually returned by the
HTTP API and MCP tools. A project result SHALL describe `id`, `org_id`, `slug`,
`name`, `repository_url`, `url`, `created_at`, `updated_at`, and `deleted_at`. The `repository_url` field SHALL contain the client-visible repository reference: the public repository URL or the host-free `<owner>/<repo>`, never the internal Forgejo address.
An attempt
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

