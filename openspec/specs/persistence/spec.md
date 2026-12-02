# persistence Specification

## Purpose
Defines durable SQLite storage for projects and attempts, so project history and
attempt state survive process restarts on the workbench data volume.

## Requirements

### Requirement: Durable project and attempt storage

Projects and attempts SHALL be persisted in a SQLite database under
`WORKBENCH_DATA_DIR`. A stored attempt SHALL retain its id, project id, prompt,
name, stage, logs, error, deployment, and timestamps. Stored projects SHALL
retain their id, slug, name, repository URL, deployment URL, timestamps, and
deletion marker.

#### Scenario: Records survive a restart

- **WHEN** a project is created and an attempt reaches `deployed`, the server is
  stopped, and a new server process starts on the same data directory
- **THEN** `GET /api/projects` returns the project with the same id and slug
- **AND** `GET /api/attempts/:id` returns the attempt with stage `deployed`, its
  logs, and its deployment

#### Scenario: A surviving project accepts new attempts

- **WHEN** the server restarts on an existing data directory
- **THEN** `POST /api/projects/:id/attempts` on a previously created project
  returns `201`
- **AND** the new attempt is recorded alongside the older attempts

#### Scenario: Deleted projects survive a restart

- **WHEN** a project is soft-deleted and the server restarts on the same data
  directory
- **THEN** the project remains absent from `GET /api/projects`
- **AND** its stored row, attempts, repository, and deployment files still exist

### Requirement: Fresh database without migration

On startup the system SHALL create the database schema when it is missing. The
system SHALL NOT import or migrate in-memory jobs, legacy job records, old job
directories, or previously deployed apps.

#### Scenario: Empty data directory initializes cleanly

- **WHEN** the server starts with an empty `WORKBENCH_DATA_DIR`
- **THEN** it creates its database and serves an empty project list

#### Scenario: Legacy artifacts are ignored

- **WHEN** the data directory contains files from the previous job-based layout
- **THEN** the server starts successfully
- **AND** no projects or attempts are created from those files

### Requirement: Restart recovery for in-flight attempts

On startup the system SHALL mark every stored attempt that is in a
non-terminal stage as `failed`, with an error stating that the attempt was
interrupted by a restart, and SHALL append a log entry recording the
interruption. Attempts already in `deployed` or `failed` SHALL be unchanged.

#### Scenario: Interrupted attempt becomes failed

- **WHEN** an attempt is stored in `generating` and the server restarts
- **THEN** the attempt's stage is `failed` after startup
- **AND** its error indicates it was interrupted by a restart
- **AND** its log contains an interruption entry

#### Scenario: Terminal attempts are untouched

- **WHEN** a stored attempt is already `deployed` or `failed` and the server
  restarts
- **THEN** its stage, error, logs, and deployment are unchanged

### Requirement: Health reports durable counts

`GET /api/health` SHALL report `status` as `ok` together with the number of live
projects and the number of attempts belonging to live projects. Soft-deleted
projects and their attempts SHALL NOT be counted.

#### Scenario: Health reflects stored records

- **WHEN** one project with one attempt is stored and a client calls
  `GET /api/health`
- **THEN** the response is `200` with `status` equal to `ok`
- **AND** it reports one project and one attempt
- **AND** the counts still match after a restart

#### Scenario: Health ignores deleted projects

- **WHEN** a project with attempts is soft-deleted and a client calls
  `GET /api/health`
- **THEN** the project and its attempts are excluded from the counts

### Requirement: Durable sessions

Authentication sessions SHALL be stored in the SQLite database under
`WORKBENCH_DATA_DIR` alongside projects and attempts. A stored session SHALL
retain its identifier, identity fields, optional ID token, creation time, and
expiry. Sessions SHALL survive a process restart until they expire, and expired
sessions SHALL be rejected and removed.

#### Scenario: Sessions survive a restart

- **WHEN** a user logs in and the server restarts against the same data
  directory
- **THEN** the existing session cookie still authenticates

#### Scenario: Expired sessions are pruned

- **WHEN** a session's expiry has passed and it is read or the server starts
- **THEN** it is treated as absent and removed from storage

#### Scenario: Fresh database includes sessions

- **WHEN** the server starts with an empty data directory while authentication
  is enabled
- **THEN** the schema includes session storage
- **AND** no migration or import of an older layout is performed

### Requirement: Durable board state

Board stages and work items SHALL be stored durably in the same database as
projects and attempts. They SHALL survive a server restart with their order,
policy, retry count, and attempt links intact.

Every stage and item SHALL be scoped to a project. A soft-deleted project's
board SHALL be unreachable through the API while its rows remain stored.

#### Scenario: Board survives restart

- **WHEN** a server restarts with a project whose board has stages and items
- **THEN** the stages, items, positions, policies, and retry counts are
  unchanged
- **AND** linked attempts still report their work-item and origin-stage ids

#### Scenario: Deleted project hides its board

- **WHEN** a project is soft-deleted
- **THEN** its board read returns `404`
- **AND** its stages and items remain stored

### Requirement: One schema for board state

The database schema SHALL create the board tables and attempt-link columns as
part of the same schema used for projects, attempts, sessions, and
conversations. There SHALL NOT be a second database or a separate schema for
board state, and no migration step SHALL be required for a fresh database.

#### Scenario: Fresh database has board tables

- **WHEN** the server opens a fresh database
- **THEN** the board tables and attempt-link columns exist
- **AND** a project can be created with its default stages without a migration

#### Scenario: Existing factory rows are unchanged

- **WHEN** the board schema is created alongside existing project and attempt
  rows
- **THEN** those rows keep their values
- **AND** attempts without a work-item link keep null link fields
