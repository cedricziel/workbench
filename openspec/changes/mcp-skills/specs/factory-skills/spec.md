## ADDED Requirements

### Requirement: Built-in factory skill

The factory SHALL ship a read-only skill named `workbench-factory` whose body
describes how to develop with the factory: resolving or creating a project,
choosing between a direct attempt and the board, waiting for an attempt,
diagnosing a failed attempt from its logs, working in a code workspace, and
verifying a deployment. Every tool name the body mentions SHALL exist in the
operation registry. Built-in skills SHALL NOT be stored in the database.

#### Scenario: The skill names only real tools

- **WHEN** the test suite extracts the tool names from the built-in body
- **THEN** each name is an operation in the registry

### Requirement: Built-in skills share the skill catalog

Listing skills SHALL return built-in skills before stored skills, and getting a
skill by name SHALL return a built-in skill when one has that name. Skill JSON
SHALL carry `builtin`, `true` for built-in skills and `false` for stored
skills. Listing and getting built-in skills SHALL succeed when no event store
is configured. Creating, updating, or deleting a skill whose name is a
built-in name SHALL return `409`. Agents MAY reference built-in skills.

#### Scenario: List includes the built-in skill

- **WHEN** an authenticated client calls `GET /api/skills`
- **THEN** the first entry is `workbench-factory` with `builtin: true`

#### Scenario: Built-in skills are read-only

- **WHEN** a client creates, updates, or deletes `workbench-factory`
- **THEN** the response is `409` and the skill is unchanged

#### Scenario: An agent references a built-in skill

- **WHEN** a client creates an agent whose skills include `workbench-factory`
- **THEN** the agent is created and its runs include the skill body

### Requirement: Console operator uses the built-in skill

The console operator's system prompt SHALL contain the `workbench-factory`
skill body, followed by the selected-project guidance.

#### Scenario: Operator prompt carries the guidance

- **WHEN** a chat turn starts
- **THEN** the system message contains the `workbench-factory` body
