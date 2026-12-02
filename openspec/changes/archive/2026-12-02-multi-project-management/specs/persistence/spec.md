# Spec Delta

## MODIFIED Requirements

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
