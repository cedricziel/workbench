## ADDED Requirements

### Requirement: Built-in factory skills

The factory SHALL ship six read-only skills, each a directory with a
`SKILL.md` and optional `references/` and `scripts/` files:
`workbench-factory`, `shipping-attempts`, `working-the-board`,
`changing-code`, `diagnosing-failures`, and `event-agents`.
`workbench-factory` SHALL state the ground rules for using the factory and
SHALL name each other built-in skill with when to load it. Its
`references/tools.md` SHALL be generated from the operation registry. Every
tool name a built-in file mentions SHALL exist in the registry, every relative
link in a `SKILL.md` SHALL resolve to a file of that skill, and the
`workbench-factory` body SHALL be at most 8 KiB. Built-in skills SHALL NOT be
stored in the database.

#### Scenario: Built-in files are consistent

- **WHEN** the test suite checks every built-in skill
- **THEN** each mentioned tool exists, each link resolves, and each skill
  passes SEP-2640 validation

#### Scenario: The tool reference matches the registry

- **WHEN** a client reads `references/tools.md` of `workbench-factory`
- **THEN** it lists every registry operation by name

### Requirement: Built-in skills share the skill catalog

Listing skills SHALL return built-in skills before stored skills, and getting a
skill by name SHALL return a built-in skill when one has that name. Skill JSON
SHALL carry `builtin` and `files`, the list of file paths with size and
`sha256:` digest; a stored skill lists only `SKILL.md`. Listing and getting
built-in skills SHALL succeed when no event store is configured. Creating,
updating, or deleting a skill whose name is a built-in name SHALL return
`409`. Agents MAY reference built-in skills.

#### Scenario: List includes the built-in skills

- **WHEN** an authenticated client calls `GET /api/skills`
- **THEN** the first entry is `workbench-factory` with `builtin: true`
- **AND** its `files` include `SKILL.md` and `references/concepts.md`

#### Scenario: Built-in skills are read-only

- **WHEN** a client creates, updates, or deletes `shipping-attempts`
- **THEN** the response is `409` and the skill is unchanged

### Requirement: Read skill files

The registry SHALL expose `read_skill_file` with `name` and `path`, served at
`GET /api/skills/{name}/files/{path}` and as an MCP tool. It SHALL return
`path`, `media_type`, and `text`. `SKILL.md` SHALL be YAML frontmatter with
`name` and `description`, a blank line, then the body, for built-in and stored
skills alike. An unknown skill or file SHALL return `404`; an absolute path or
a path with `..` SHALL return `400`.

#### Scenario: Read a reference

- **WHEN** a client reads `references/app-contract.md` of `shipping-attempts`
- **THEN** the result is `text/markdown` and describes `app.json`

#### Scenario: Reject a traversal

- **WHEN** a client reads `../workbench-factory/SKILL.md` of `changing-code`
- **THEN** the response is `400`

### Requirement: Console operator uses the built-in skills

The console operator's system prompt SHALL contain the `workbench-factory`
body, then the name and description of every other built-in skill, then the
selected-project guidance. The operator SHALL load further guidance through
`get_skill` and `read_skill_file`.

#### Scenario: Operator prompt carries the guidance

- **WHEN** a chat turn starts
- **THEN** the system message contains the `workbench-factory` body
- **AND** it names `changing-code` with its description
