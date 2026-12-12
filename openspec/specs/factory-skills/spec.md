# factory-skills Specification

## Purpose

TBD - created by archiving change mcp-skills. Update Purpose after archive.

## Requirements

### Requirement: Built-in factory skills

The factory SHALL ship six read-only skills, each a directory with a
`SKILL.md` and `references/` files: `workbench-factory`,
`shipping-attempts`, `working-the-board`, `changing-code`,
`diagnosing-failures`, and `event-agents`. `workbench-factory` SHALL state the
ground rules for using the factory, the core loop through `create_project`,
`submit_attempt`, and `wait_for_attempt`, and when to load each other built-in
skill. `workbench-factory/references/tools.md` SHALL be generated from the
operation registry plus `wait_for_attempt`;
`event-agents/references/agent-tools.md` from the agent tool list; and
`event-agents/references/placeholders.md` from the trigger placeholders.
Built-in skills SHALL NOT be stored in the database.

A tool mention is a backticked identifier starting with `list_`, `get_`,
`create_`, `update_`, `delete_`, `submit_`, `wait_`, `move_`, `start_`,
`open_`, `close_`, `read_`, `write_`, `run_`, `publish_`, or `post_`. Every
tool mention in a built-in file SHALL be a registry operation,
`wait_for_attempt`, or an agent tool. Every relative link in a `SKILL.md` SHALL
resolve to a file of that skill.

#### Scenario: Built-in files are consistent

- **WHEN** the test suite checks every built-in skill
- **THEN** each tool mention is known, each link resolves, and each skill
  passes SEP-2640 validation

#### Scenario: The tool reference matches the registry

- **WHEN** a client reads `references/tools.md` of `workbench-factory`
- **THEN** it names every registry operation and `wait_for_attempt`

### Requirement: Skill names

A skill name SHALL be 1–48 characters of lowercase ASCII letters, digits, and
hyphens, SHALL NOT start or end with a hyphen, and SHALL NOT contain two
consecutive hyphens. An invalid name SHALL return `400`.

#### Scenario: Reject consecutive hyphens

- **WHEN** a client creates a skill named `two--words`
- **THEN** the response is `400`

### Requirement: Built-in skills share the skill catalog

Listing skills SHALL return built-in skills first (`workbench-factory`, then
the others by name), then stored skills newest first. Getting a skill by name
SHALL return a built-in skill when one has that name. Skill JSON SHALL carry
`builtin` and `files`, the list of file paths with size and `sha256:` digest;
a stored skill lists only `SKILL.md`. Built-in skills SHALL have `null`
`created_at` and `updated_at`. Listing and getting built-in skills SHALL
succeed when no event store is configured. Creating, updating, or deleting a
skill whose name is a built-in name SHALL return `409`, also when no event
store is configured.

#### Scenario: List includes the built-in skills

- **WHEN** an authenticated client calls `GET /api/skills`
- **THEN** the first entry is `workbench-factory` with `builtin: true`
- **AND** its `files` include `SKILL.md` and `references/concepts.md`

#### Scenario: Built-in skills are read-only

- **WHEN** a client creates, updates, or deletes `shipping-attempts`
- **THEN** the response is `409` and the skill is unchanged

#### Scenario: Built-in skills without an event store

- **WHEN** the factory runs without an event store and a client lists skills
- **THEN** the result is the six built-in skills

### Requirement: Event agents use stored skills only

Creating or updating an agent whose skills include a built-in skill name SHALL
return `400`. Agent runs SHALL load skills from the event store only.

#### Scenario: Reject a built-in skill on an agent

- **WHEN** a client creates an agent whose skills include `changing-code`
- **THEN** the response is `400`

### Requirement: Read skill files

The registry SHALL expose the read-only operation `read_skill_file` with
`name` and `path`, served at `GET /api/skills/{name}/file?path=<path>` and as
an MCP tool. It SHALL return `path`, `media_type`, and `text`; `.md` files
SHALL be `text/markdown` and other files `text/plain`. An unknown skill or
file SHALL return `404`; an absolute path or a path with `..` SHALL return
`400`. A stored skill SHALL have exactly one file, `SKILL.md`.

`SKILL.md` SHALL be `---`, `name: <name>`, `description: <description>` as a
YAML double-quoted scalar, `---`, a blank line, then the body, for built-in and
stored skills alike. Rendering SHALL be deterministic.

#### Scenario: Read a reference

- **WHEN** a client reads `references/app-contract.md` of `shipping-attempts`
- **THEN** the media type is `text/markdown` and the text describes `workbench.app.toml`

#### Scenario: Reject a traversal

- **WHEN** a client reads `../workbench-factory/SKILL.md` of `changing-code`
- **THEN** the response is `400`

#### Scenario: A description round-trips

- **WHEN** a stored skill's description contains `: `, a quote, and a newline
- **THEN** its `SKILL.md` frontmatter parses back to the same description
- **AND** reading it twice yields the same bytes

### Requirement: Shared factory guidance

The factory SHALL render one guidance text: the `workbench-factory` body, then
the name and description of every other built-in skill, then how to load a
skill (`get_skill`, `read_skill_file`, or `skill://` URIs). The text SHALL be
at most 8 KiB. The console operator's system prompt SHALL be this text
followed by the selected-project guidance. `read_skill_file` and `get_skill`
SHALL run in the console without approval.

#### Scenario: Operator prompt carries the guidance

- **WHEN** a chat turn starts
- **THEN** the system message contains the `workbench-factory` body
- **AND** it names `changing-code` with its description
