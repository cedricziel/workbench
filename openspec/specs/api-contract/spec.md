# api-contract Specification

## Purpose
Defines the single operation registry that describes every factory operation and
the machine-readable OpenAPI document generated from it, so HTTP, MCP, and
documentation cannot drift apart.

## Requirements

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

### Requirement: OpenAPI document endpoint

The system SHALL serve an OpenAPI 3.1 JSON document at `GET /openapi.json` with
content type `application/json`. The document SHALL contain the `openapi`
version, API title and version, every registry operation under `paths` with its
method, and the JSON schemas referenced by those operations under `components`.

#### Scenario: Fetch the API description

- **WHEN** a client calls `GET /openapi.json`
- **THEN** the response is `200` with a JSON object whose `openapi` field starts
  with `3.1`
- **AND** `paths` contains `/api/projects` and `/api/projects/{id}`
- **AND** each operation lists the request body or responses it supports

#### Scenario: Path parameters are declared

- **WHEN** an operation path contains a placeholder such as `{id}`
- **THEN** the corresponding operation declares that placeholder as a required
  path parameter of type string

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

### Requirement: Registry-derived tool metadata

Each registry entry SHALL declare a human-readable tool `title`, a read-only
flag, a destructive flag, and an idempotent flag in addition to its name,
description, input schema, and response schema. The MCP `tools/list` entry SHALL
be generated from those fields; no second list of titles or annotations SHALL
exist.

#### Scenario: Adding a tool requires one registry entry

- **WHEN** a tool is added to the operation registry with its metadata
- **THEN** it appears in `tools/list` with its title and annotations
- **AND** no other source file lists the tool

#### Scenario: Delete tools are destructive

- **WHEN** a client reads the registry-derived catalog
- **THEN** every delete operation is marked destructive
- **AND** its read-only flag is false

### Requirement: Self-contained output schemas

Each registry operation's response schema SHALL be reusable as a tool
`outputSchema`. Referenced components SHALL be inlined into `$defs` and every
`$ref` SHALL be rewritten to `#/$defs/<Name>`, so the schema is valid outside
the OpenAPI document. The inliner SHALL refuse a cyclic reference instead of
looping.

#### Scenario: Output schema has no OpenAPI references

- **WHEN** a client reads the catalog
- **THEN** no tool `outputSchema` contains `#/components/schemas/`
- **AND** every `$ref` resolves within the same schema

#### Scenario: Cyclic schema is rejected

- **WHEN** a synthetic schema references itself through the inliner
- **THEN** the inliner returns an error
- **AND** it does not recurse forever

### Requirement: OpenAPI and MCP share response shapes

The OpenAPI response component and the tool `outputSchema` for one operation
SHALL describe the same value. A change to a response component SHALL change
both views.

#### Scenario: Project response matches both views

- **WHEN** an operation returns `Project`
- **THEN** `/openapi.json` references the `Project` component
- **AND** the tool `outputSchema` has the same required keys after inlining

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

### Requirement: Decision operations use the shared registry

The shared operation registry SHALL include the decision inbox, history, single-answer, and bulk-answer operations. Each entry SHALL define its schemas, status codes, and HTTP and MCP surfaces as applicable.

#### Scenario: Registry drives decision routes and tools

- **WHEN** a client reads `/openapi.json` or calls MCP `tools/list`
- **THEN** each decision HTTP operation appears in OpenAPI
- **AND** only the two registered decision read tools appear in MCP

### Requirement: Decision operation routes

The decision operations SHALL use the following routes and registry ids:

- `get_decision_inbox` — `GET /api/orgs/{org_id}/decision-inbox`;
- `get_decision_history` — `GET /api/orgs/{org_id}/decisions/{decision_id}/history`;
- `answer_decision` — `POST /api/orgs/{org_id}/decisions/{decision_id}/answer`;
- `answer_decisions` — `POST /api/orgs/{org_id}/decision-answers`.

The first two operations SHALL have matching MCP tool names. The answer operations SHALL be HTTP-only.

#### Scenario: Document decision routes

- **WHEN** a client reads `/openapi.json`
- **THEN** all four decision routes and their request and response schemas are present

### Requirement: Decision operations enforce org membership

Every decision operation SHALL resolve the authenticated actor's org membership. An unknown or foreign-org decision SHALL return `404` without exposing decision data.

#### Scenario: Reject a foreign org decision

- **WHEN** an actor reads or answers a decision in an org they do not belong to
- **THEN** the operation returns `404` with no decision data or mutation

#### Scenario: Answer operations are not MCP tools

- **WHEN** an MCP client lists tools
- **THEN** `answer_decision` and `answer_decisions` are absent

### Requirement: Workflow gate policy routes

The HTTP API SHALL expose `GET` and `PATCH /api/orgs/:org_id/workflow-policy` for org policy and `GET` and `PATCH /api/projects/:id/workflow-gates` for project overrides and effective values. Responses SHALL identify the four gates and include enabled, locked, override, and effective values where they apply. Unknown or inaccessible orgs and projects SHALL return `404`.

#### Scenario: Read org workflow policy
- **WHEN** an org member requests its workflow policy
- **THEN** the response lists `spec`, `preview`, `promote`, and `operator-review` settings

#### Scenario: Read effective project gates
- **WHEN** an org member reads a project's gate settings
- **THEN** the response includes its overrides and effective values after org locks

#### Scenario: Update project gate override
- **WHEN** an org member patches a project gate override
- **THEN** the response returns the updated override and effective value

### Requirement: Gate decision uses the existing answer contract

The API SHALL use the existing decision answer route for gate verdicts. Gate answers SHALL accept only the values `proceed` or `stop`, and the response SHALL include the updated decision and attempt state. The API SHALL NOT expose a separate gate approval route.

#### Scenario: Answer a gate
- **WHEN** an authorized reviewer posts `proceed` or `stop` to the existing decision answer route
- **THEN** the response includes the recorded decision answer and updated attempt

#### Scenario: Reject an invalid gate verdict
- **WHEN** a caller posts any other answer to a gate decision
- **THEN** the API returns a validation error and leaves the gate open

### Requirement: Manage customer contacts, sheets, and intake profiles over HTTP

The authenticated API SHALL expose project-scoped management routes for contacts, sheets, link replacement and revocation, intake profiles, and intake results. Each route SHALL call Factory and SHALL return `404` for an unknown or foreign project.

#### Scenario: Use the customer management routes
- **WHEN** an org member uses the customer management API
- **THEN** the API exposes `GET` and `POST /api/projects/:id/customer-contacts`, `PATCH /api/projects/:id/customer-contacts/:contact_id`, `POST /api/projects/:id/customer-sheets`, `GET /api/projects/:id/customer-sheets/:sheet_id`, `POST /api/projects/:id/customer-sheets/:sheet_id/link`, `POST /api/projects/:id/customer-sheets/:sheet_id/revoke`, `GET` and `PUT /api/projects/:id/customer-intake/profile`, and `GET /api/projects/:id/customer-intakes/:intake_id`

#### Scenario: Create a customer sheet
- **WHEN** an org member posts selected customer decision ids and a contact id to `POST /api/projects/:id/customer-sheets`
- **THEN** the response returns sheet metadata and the raw signed link exactly once

#### Scenario: Read sheet metadata
- **WHEN** an org member calls `GET /api/projects/:id/customer-sheets/:sheet_id`
- **THEN** the response returns expiry, language, decision ids, and answer state without the raw link

#### Scenario: Revoke a sheet link
- **WHEN** an org member posts to `POST /api/projects/:id/customer-sheets/:sheet_id/revoke`
- **THEN** the response confirms revocation and the link no longer grants public access

#### Scenario: Replace a lost sheet link
- **WHEN** an org member posts to `POST /api/projects/:id/customer-sheets/:sheet_id/link`
- **THEN** the response returns one new signed link and revokes the previous link

### Requirement: Expose narrowly scoped public sheet routes

The API SHALL expose `GET /customer/sheets/:token`, `POST /customer/sheets/:token/decisions/:decision_id/answer`, and `POST /customer/sheets/:token/intake`. These routes SHALL accept the signed link as their only authorization and SHALL not expose other project, org, decision, or sheet operations. The intake route SHALL accept `text/csv` bodies only.

#### Scenario: Read a public sheet
- **WHEN** a caller opens a valid token at `GET /customer/sheets/:token`
- **THEN** the response renders the captured sheet as escaped HTML with `Referrer-Policy: no-referrer`

#### Scenario: Submit an answer
- **WHEN** a caller submits a listed option or plain-text form answer to the answer route
- **THEN** the response renders the updated sheet without exposing org or membership data

#### Scenario: Submit intake data
- **WHEN** a caller submits a CSV file to the intake route for a sheet with an intake profile
- **THEN** the response renders the intake result and created data-gap questions

#### Scenario: Reject invalid public input
- **WHEN** a public request has an invalid body, token, or route resource
- **THEN** the response returns `400` for malformed input or `404` for inaccessible resources without writing an answer or intake result

#### Scenario: Report a public rate limit
- **WHEN** a valid link exceeds its request limit
- **THEN** the response is `429` with a retry interval and no customer content

### Requirement: Keep customer-link answers out of the MCP write surface

MCP SHALL NOT expose a customer answer or upload operation. A customer link SHALL NOT authorize MCP calls.

#### Scenario: Reject customer writes through MCP
- **WHEN** a caller presents a customer sheet token to MCP or invokes a customer answer or upload tool
- **THEN** MCP returns an authorization or unknown-tool error and writes nothing
