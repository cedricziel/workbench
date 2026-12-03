# Spec Delta

## ADDED Requirements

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
