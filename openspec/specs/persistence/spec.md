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
