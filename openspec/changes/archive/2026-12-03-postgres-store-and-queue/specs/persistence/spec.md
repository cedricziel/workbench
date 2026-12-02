# Spec Delta

## MODIFIED Requirements

### Requirement: Durable project and attempt storage

Projects and attempts SHALL be persisted in a Postgres database reached through
`WORKBENCH_DATABASE_URL`. A stored attempt SHALL retain its id, project id,
prompt, name, stage, logs, error, deployment, and timestamps. Stored projects
SHALL retain their id, slug, repository URL, deployment URL, and timestamps.
Record order SHALL be stable, so listings newest first do not depend on clock
resolution. The database SHALL NOT live under `WORKBENCH_DATA_DIR`, which holds
only repositories, worktrees, builds, and deployments.

#### Scenario: Records survive a restart

- **WHEN** a project is created and an attempt reaches `deployed`, the server is
  stopped, and a new server process starts against the same database
- **THEN** `GET /api/projects` returns the project with the same id and slug
- **AND** `GET /api/attempts/:id` returns the attempt with stage `deployed`, its
  logs, and its deployment

#### Scenario: Deleted projects survive a restart

- **WHEN** a project is soft-deleted and the server restarts against the same
  database
- **THEN** the project remains absent from `GET /api/projects`
- **AND** its stored row, attempts, repository, and deployment files still exist

#### Scenario: A surviving project accepts new attempts

- **WHEN** the server restarts against an existing database
- **THEN** `POST /api/projects/:id/attempts` on a previously created project
  returns `201`
- **AND** the new attempt is recorded alongside the older attempts

#### Scenario: Attempts cannot outlive their project

- **WHEN** an attempt references a project id that does not exist
- **THEN** the write is rejected as a storage error
- **AND** no attempt row is created

### Requirement: Fresh database without migration

On startup the system SHALL create the schema when it is missing. The system
SHALL NOT import a previous SQLite database, in-memory jobs, legacy job records,
old job directories, or previously deployed apps. A `workbench.db` file left in
`WORKBENCH_DATA_DIR` SHALL be ignored.

#### Scenario: Empty data directory initializes cleanly

- **WHEN** the server starts against an empty database
- **THEN** it creates its schema and serves an empty project list

#### Scenario: Legacy artifacts are ignored

- **WHEN** `WORKBENCH_DATA_DIR` contains files from the previous job-based or
  SQLite layout
- **THEN** the server starts successfully
- **AND** no projects or attempts are created from those files

### Requirement: Restart recovery for in-flight attempts

On startup the system SHALL mark every stored attempt whose stage is
`generating`, `building`, or `deploying` as `failed`, with an error stating that
the attempt was interrupted by a restart, and SHALL append a log entry recording
the interruption. Attempts in `queued` SHALL be left queued for dispatch.
Attempts already in `deployed` or `failed` SHALL be unchanged.

#### Scenario: Interrupted attempt becomes failed

- **WHEN** an attempt is stored in `generating` and the server restarts
- **THEN** the attempt's stage is `failed` after startup
- **AND** its error indicates it was interrupted by a restart
- **AND** its log contains an interruption entry

#### Scenario: Queued attempts are not failed

- **WHEN** an attempt is stored in `queued` and the server restarts
- **THEN** the attempt's stage is still `queued` after startup
- **AND** its error and logs are unchanged

#### Scenario: Terminal attempts are untouched

- **WHEN** a stored attempt is already `deployed` or `failed` and the server
  restarts
- **THEN** its stage, error, logs, and deployment are unchanged

## ADDED Requirements

### Requirement: Conversation and board tables share the factory schema

Threads, messages, pending approvals, board stages, and work items SHALL be
stored in the same database as projects and attempts and created by the same
schema step. A thread SHALL reference an existing project or no project, and a
message or approval SHALL belong to exactly one thread. Deleting a thread SHALL
delete its messages and approvals in the same operation. Message order within a
thread SHALL be stable and independent of timestamp resolution.

A board stage and a work item SHALL belong to exactly one project. A work item's
stage, a stage's success target, and an attempt's work item and origin stage
SHALL belong to the same project as the row that references them. An attempt
SHALL reference at most one work item, and a work item SHALL NOT have more than
one attempt in flight at a time, counting a queued attempt as in flight. A retry
budget SHALL NOT be negative on either a stage or a work item.

#### Scenario: One schema covers factory, conversation, and board state

- **WHEN** the server starts against an empty database
- **THEN** tables for projects, attempts, threads, messages, approvals, board
  stages, and work items all exist
- **AND** a thread can be stored referencing an existing project

#### Scenario: A work item cannot point at another project's stage

- **WHEN** a work item in project A is stored with a stage that belongs to
  project B
- **THEN** the write is rejected as a storage error
- **AND** no work item row is created

#### Scenario: A work item has at most one attempt in flight

- **WHEN** a work item already has a queued or running attempt and another attempt
  is stored for it
- **THEN** the write is rejected as a storage error
- **AND** the existing attempt is unchanged

#### Scenario: A thread without a project is stored as unscoped

- **WHEN** a thread is created without a project and then read
- **THEN** it is returned with no project association
- **AND** its messages are readable

#### Scenario: Deleting a thread removes only its own rows

- **WHEN** a thread with messages and a pending approval is deleted
- **THEN** its messages and approvals are removed
- **AND** other threads, their messages, and all projects and attempts remain
