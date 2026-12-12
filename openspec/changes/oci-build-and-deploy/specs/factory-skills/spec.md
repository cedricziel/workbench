## MODIFIED Requirements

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
