# api-contract Specification

## Purpose

Defines the single operation registry that describes every factory operation and
the machine-readable OpenAPI document generated from it, so HTTP, MCP, and
documentation cannot drift apart.

## ADDED Requirements

### Requirement: Shared operation registry

The system SHALL maintain one registry of factory operations. Each entry SHALL
have a stable kebab-case operation id, an HTTP method and path, an MCP tool name,
a human-readable description, a JSON input schema, a JSON success schema, and a
read-only flag. The registry SHALL include every operation that creates, reads,
renames, deletes, or builds a project.

#### Scenario: Registry entry exists for each management operation

- **WHEN** a client reads `/openapi.json`
- **THEN** the document contains operations for project creation, listing,
  reading, renaming, deleting, attempt submission, attempt listing, attempt
  reading, and health
- **AND** each operation has a non-empty id, description, and request or
  response schema as appropriate

#### Scenario: Adding an operation requires one registry entry

- **WHEN** an operation is added to the registry
- **THEN** it appears in `/openapi.json` and in the MCP `tools/list` response
  without editing a second list of endpoints or tools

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

Every registry operation SHALL be callable over the HTTP API and as an MCP tool.
The MCP `tools/list` inventory SHALL be generated from the registry, and the
OpenAPI document SHALL be generated from the same registry. A contract test
SHALL fail when a registry operation is absent from either surface.

#### Scenario: Every tool has an HTTP operation

- **WHEN** an MCP client lists tools
- **THEN** every returned tool name maps to a registry operation
- **AND** that operation's HTTP method and path respond on the server rather
  than `404` or `405`

#### Scenario: Every HTTP operation is documented

- **WHEN** the contract test walks the registry
- **THEN** each operation's method and path appears in `/openapi.json`
- **AND** each operation's name appears in the MCP tool inventory

### Requirement: Schema accuracy

The schemas in the registry SHALL describe the JSON actually returned by the
HTTP API and MCP tools. A project result SHALL describe `id`, `slug`, `name`,
`repository_url`, `url`, `created_at`, `updated_at`, and `deleted_at`. An attempt
result SHALL describe `id`, `project_id`, `name`, `prompt`, `stage`, `logs`,
`error`, `deployment`, `created_at`, and `updated_at`.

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
