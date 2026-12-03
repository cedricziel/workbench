# Spec Delta

## ADDED Requirements

### Requirement: Durable webhook and agent storage

The system SHALL store webhook deliveries, agent definitions, skills, triggers,
and agent runs in additive tables in the Postgres database configured by
`WORKBENCH_DATABASE_URL`. Existing projects, attempts, sessions, threads, and
board rows SHALL be preserved and SHALL NOT be rewritten.

- A delivery SHALL retain its provider, delivery id, event, action, repository,
  number, actor, status, reason, optional run id, raw payload, and received time.
  The provider and provider delivery id SHALL be unique together.
- An agent SHALL retain its name, description, system prompt, tools, skills,
  maximum turns, creation time, and update time.
- A skill SHALL retain its name, description, body, creation time, and update
  time.
- A trigger SHALL retain its id, name, agent, provider, event, actions,
  repository patterns, prompt, enabled flag, creation time, and update time.
- A run SHALL retain its id, delivery id, agent, trigger name, status,
  repository, number, head SHA, prompt, logs, output, error, creation time, and
  update time.

Schema creation SHALL be idempotent and additive, using the same single DDL
statement as the rest of the store. Starting twice against one database SHALL
not drop or rewrite rows.

#### Scenario: Event records survive a restart

- **WHEN** a delivery creates a run and the server restarts against the same
  database
- **THEN** the delivery and run are still readable with the same ids and states

#### Scenario: Existing factory rows are preserved

- **WHEN** the event tables are created in a database that already has projects,
  attempts, sessions, threads, or board rows
- **THEN** those rows are unchanged
- **AND** no project, attempt, session, thread, or board row is copied or
  rewritten

#### Scenario: Schema creation is idempotent

- **WHEN** the server starts twice against the same database
- **THEN** the second start creates no duplicate table or constraint
- **AND** existing event rows are unchanged

### Requirement: Restart recovery for interrupted runs

On startup the system SHALL mark every stored run that is `queued` or `running`
as `failed`, with an error stating that the run was interrupted by a restart, and
SHALL append a log entry recording the interruption. Runs already in `succeeded`
or `failed` SHALL be unchanged.

#### Scenario: Interrupted run becomes failed

- **WHEN** a run is stored in `running` and the server restarts
- **THEN** its status is `failed` after startup
- **AND** its error indicates it was interrupted by a restart
- **AND** its log contains an interruption entry

#### Scenario: Terminal runs are untouched

- **WHEN** a stored run is already `succeeded` or `failed` and the server
  restarts
- **THEN** its status, output, error, and logs are unchanged
