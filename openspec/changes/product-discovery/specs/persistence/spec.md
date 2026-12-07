# Spec Delta

## ADDED Requirements

### Requirement: Durable discovery storage

The system SHALL persist org personas, persona versions, project roster
entries, user stories, jobs and discovery revisions in the SQLite database under
`WORKBENCH_DATA_DIR`, alongside projects and attempts.

A stored persona SHALL retain its org, content, version, origin, creator and
last editor, and archive time. A stored roster entry SHALL retain its project,
persona and pinned version. A stored story or job SHALL retain its project,
persona reference, content, creator, last editor and archive time. A stored
revision SHALL retain its project, counter, snapshot, snapshot digest, pinned
persona versions, creator, and approval actor and time.

The revision table SHALL enforce a unique constraint on project and counter. A
batch of operations SHALL execute inside one database transaction, so a failure
leaves no partial write.

#### Scenario: A duplicate counter is rejected

- **WHEN** two revision rows are inserted for the same project and counter
- **THEN** the second insert fails
- **AND** the project holds one revision at that counter

#### Scenario: Attribution survives a restart

- **WHEN** a persona is created and updated, and the server restarts
- **THEN** `created_by` names the creating member
- **AND** `updated_by` names the member who made the last update

The schema SHALL be created when missing. The system SHALL NOT import or
migrate discovery data from any earlier layout.

#### Scenario: Records survive a restart

- **WHEN** a persona, a roster entry, a story, a job and a revision are created,
  the server is stopped, and a new process starts on the same data directory
- **THEN** `GET /api/projects/:id/discovery` returns the same working set
- **AND** reading the revision returns the same snapshot

#### Scenario: Persona versions survive a restart

- **WHEN** a persona is updated to version two and the server restarts
- **THEN** the persona reports version two
- **AND** version one is still readable

#### Scenario: A fresh data directory has the tables

- **WHEN** the server starts with an empty `WORKBENCH_DATA_DIR`
- **THEN** the schema includes the discovery tables
- **AND** no project reports discovery records

### Requirement: Discovery records follow project deletion

Soft-deleting a project SHALL NOT delete its stories, jobs, roster entries or
revisions. Discovery reads for a soft-deleted project SHALL return `404`.

#### Scenario: A deleted project keeps its records

- **WHEN** a project with a story and a revision is soft-deleted
- **THEN** `GET /api/projects/:id/discovery` returns `404`
- **AND** the story and revision rows remain stored
