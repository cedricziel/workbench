## ADDED Requirements

### Requirement: Skills extension

The server SHALL declare the `io.modelcontextprotocol/skills` extension with
directory reads. `skills/list` SHALL return every skill from the factory
catalog in catalog order, each at `skill://<name>/SKILL.md` with frontmatter
`name` and `description` and a manifest of every file: its
`skill://<name>/<path>` URI, `sha256:` digest, and size in bytes. `skills/get`
SHALL return the same entry for one skill URI and error `-32602` for an
unknown skill. `resources/read` of a skill file URI SHALL return the same text
and media type as `read_skill_file`. `resources/directory/read` SHALL list the
direct children of `skill://<name>/` and its subdirectories, marking
directories `inode/directory`. `skills/list`, `skills/get`, and skill reads
SHALL carry `ttlMs` and cache scope `private`.

#### Scenario: List skills

- **WHEN** a client calls `skills/list`
- **THEN** the first skill is `skill://workbench-factory/SKILL.md`
- **AND** stored skills follow with their own URIs

#### Scenario: Read a skill file and verify it

- **WHEN** a client calls `skills/get` for `shipping-attempts` and reads each
  manifest URI
- **THEN** each file's size and digest match the manifest entry

#### Scenario: Browse a skill directory

- **WHEN** a client reads the directory `skill://shipping-attempts/`
- **THEN** the children include `SKILL.md` and the directory `references/`

#### Scenario: Unknown skill

- **WHEN** a client calls `skills/get` for `skill://missing/SKILL.md`
- **THEN** the response is error `-32602`

### Requirement: Instructions carry the factory guidance

The `server/discover` instructions SHALL be the shared factory guidance, the
same text the console operator receives, so they name `create_project`,
`submit_attempt`, `wait_for_attempt`, and `skill://workbench-factory/SKILL.md`.
Each workflow prompt SHALL name the built-in skill for its workflow.

#### Scenario: Discover the guidance

- **WHEN** a client calls `server/discover`
- **THEN** the instructions equal the console operator's guidance text

## MODIFIED Requirements

### Requirement: Project-first tool inventory

The MCP `tools/list` response SHALL expose exactly these tools:
`get_health`, `create_project`, `list_projects`, `get_project`,
`update_project`, `delete_project`, `submit_attempt`, `list_attempts`,
`get_attempt`, `list_deliveries`, `get_delivery`, `list_agents`, `create_agent`,
`get_agent`, `update_agent`, `delete_agent`, `list_skills`, `create_skill`,
`get_skill`, `read_skill_file`, `update_skill`, `delete_skill`,
`list_triggers`, `create_trigger`, `get_trigger`, `update_trigger`,
`delete_trigger`, `list_runs`, `get_run`, `wait_for_attempt`, `get_overview`,
`get_board`, `create_stage`, `update_stage`, `delete_stage`,
`create_work_item`, `get_work_item`, `update_work_item`, `move_work_item`,
`delete_work_item`, and `start_work_item`.
No job-shaped or legacy tool names SHALL be advertised. The inventory SHALL be
generated from the shared operation registry, with `wait_for_attempt` as the
only tool that has no HTTP counterpart. The same inventory SHALL be returned
over every transport, in a deterministic order that does not change while the
registry is unchanged.

#### Scenario: Tool list is project-first

- **WHEN** an MCP client calls `tools/list`
- **THEN** the returned tool names are `get_health`, `create_project`,
  `list_projects`, `get_project`, `update_project`, `delete_project`,
  `submit_attempt`, `list_attempts`, `get_attempt`, `list_deliveries`,
  `get_delivery`, `list_agents`, `create_agent`, `get_agent`, `update_agent`,
  `delete_agent`, `list_skills`, `create_skill`, `get_skill`,
  `read_skill_file`, `update_skill`, `delete_skill`, `list_triggers`,
  `create_trigger`, `get_trigger`, `update_trigger`, `delete_trigger`,
  `list_runs`, `get_run`, `wait_for_attempt`, `get_overview`, `get_board`,
  `create_stage`, `update_stage`, `delete_stage`, `create_work_item`,
  `get_work_item`, `update_work_item`, `move_work_item`, `delete_work_item`,
  and `start_work_item`
- **AND** the order is stable across calls

#### Scenario: Removed tools are not callable

- **WHEN** an MCP client calls a tool name outside that set
- **THEN** the response is a JSON-RPC error with code `-32602`

#### Scenario: Inventory matches across transports

- **WHEN** a client lists tools once over stdio and once over HTTP
- **THEN** both responses contain the same tool names, descriptions, titles,
  input schemas, output schemas, and annotations

### Requirement: Agent, skill, trigger, and run tools

The MCP surface SHALL expose the event-agent management operations from the
shared registry: `list_deliveries`, `get_delivery`, `list_agents`,
`create_agent`, `get_agent`, `update_agent`, `delete_agent`, `list_skills`,
`create_skill`, `get_skill`, `read_skill_file`, `update_skill`,
`delete_skill`, `list_triggers`, `create_trigger`, `get_trigger`,
`update_trigger`, `delete_trigger`, `list_runs`, and `get_run`. Each SHALL
accept the same arguments as its HTTP operation and return the same JSON.
Referenced agents, skills, and triggers SHALL NOT be deleted while another
definition references them.

#### Scenario: Manage agent definitions over MCP

- **WHEN** a client creates an agent, reads it, updates it, and deletes it
- **THEN** each result is not an error and carries the definition JSON
- **AND** deleting a referenced agent returns a tool error

#### Scenario: Read deliveries and runs over MCP

- **WHEN** a client calls `list_deliveries`, `get_delivery`, `list_runs`, or
  `get_run` for an existing record
- **THEN** the result is the same JSON as the HTTP endpoint

#### Scenario: Read a skill file over MCP

- **WHEN** a client calls `read_skill_file` for `workbench-factory` and
  `references/tools.md`
- **THEN** the result is the same JSON as the HTTP endpoint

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
