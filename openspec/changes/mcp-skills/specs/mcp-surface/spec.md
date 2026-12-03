## ADDED Requirements

### Requirement: Skills extension

The server SHALL declare the `io.modelcontextprotocol/skills` extension without
directory reads. `skills/list` SHALL return every skill from the factory
catalog, built-in skills first, each at `skill://<name>/SKILL.md` with
frontmatter `name` and `description` and a manifest of one resource: the
`SKILL.md` URI, its `sha256:` digest, and its size in bytes. `skills/get` SHALL
return the same entry for one skill URI and error `-32602` for an unknown
skill. `resources/read` of a skill URI SHALL return `text/markdown` whose bytes
match the manifest: YAML frontmatter with `name` and `description`, a blank
line, then the body. Skill reads SHALL be cache-scoped `private`.

#### Scenario: List skills

- **WHEN** a client calls `skills/list`
- **THEN** the first skill is `skill://workbench-factory/SKILL.md`
- **AND** stored skills follow with their own URIs

#### Scenario: Read a skill and verify it

- **WHEN** a client calls `skills/get` for a stored skill and reads its URI
- **THEN** the text starts with frontmatter naming the skill
- **AND** its size and digest match the manifest entry

#### Scenario: Unknown skill

- **WHEN** a client calls `skills/get` for `skill://missing/SKILL.md`
- **THEN** the response is error `-32602`

### Requirement: Instructions point to the factory skill

The `server/discover` instructions SHALL tell the client to read
`skill://workbench-factory/SKILL.md`, or call `get_skill` with
`workbench-factory`, before starting work.

#### Scenario: Discover the guidance

- **WHEN** a client calls `server/discover`
- **THEN** the instructions mention `skill://workbench-factory/SKILL.md`

## MODIFIED Requirements

### Requirement: Factory resources

The server SHALL declare the `resources` capability and expose factory state at
`workbench://` URIs. It SHALL list the roots `workbench://projects`,
`workbench://deliveries`, `workbench://agents`, `workbench://triggers`, and
`workbench://runs`, and SHALL publish templates for
`workbench://projects/{slug}`, `workbench://projects/{slug}/board`,
`workbench://projects/{slug}/attempts`, `workbench://attempts/{id}`,
`workbench://attempts/{id}/logs`, and one entity URI for deliveries, agents,
triggers, and runs. Skills SHALL be served only at `skill://` URIs. Reads SHALL
return `application/json`, except attempt logs which SHALL return
`text/markdown`. Resource reads SHALL be cache-scoped `private` and SHALL
return error `-32602` for an unknown or deleted resource.

#### Scenario: List resources and templates

- **WHEN** a client calls `resources/list` and `resources/templates/list`
- **THEN** the roots include `workbench://projects`
- **AND** the templates include `workbench://projects/{slug}/board`
- **AND** neither lists a `workbench://skills` URI
- **AND** both results carry caching hints

#### Scenario: Read a project and its board

- **WHEN** a client reads `workbench://projects/{slug}` and its `/board`
- **THEN** the content is JSON with the project slug and the ordered board

#### Scenario: Read attempt logs as Markdown

- **WHEN** a client reads `workbench://attempts/{id}/logs`
- **THEN** the content type is `text/markdown`
- **AND** the text names the attempt stage and includes a Logs section

#### Scenario: Unknown resources are invalid params

- **WHEN** a client reads `workbench://projects/missing`
- **THEN** the response is error `-32602`
