# persistence Specification

## Purpose
Defines durable SQLite storage for projects and attempts, so project history and
attempt state survive process restarts on the workbench data volume.

## Requirements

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

Startup SHALL create schema only when no Workbench tables exist. It SHALL NOT
import earlier SQLite data, in-memory jobs, legacy jobs or directories, or
deployed apps, and SHALL ignore `WORKBENCH_DATA_DIR/workbench.db`. A marker with
a non-current version, or application tables without a current marker, SHALL
cause startup to fail before DDL and report found (or `unversioned`) and
expected versions, plus that Workbench does not migrate schemas and the
database must be dropped and recreated.

#### Scenario: Empty data directory initializes cleanly

- **WHEN** the server starts against an empty database
- **THEN** it creates its schema and serves an empty project list

#### Scenario: Legacy artifacts are ignored

- **WHEN** `WORKBENCH_DATA_DIR` contains files from the previous job-based or
  SQLite layout
- **THEN** the server starts successfully
- **AND** no projects or attempts are created from those files

#### Scenario: Stale version is rejected before DDL

- **WHEN** the server starts against a database whose schema marker contains a
  version other than the current version
- **THEN** startup fails without applying schema DDL
- **AND** the error names the found and expected versions
- **AND** the error says Workbench does not migrate schemas and the database
  must be dropped and recreated

#### Scenario: Unversioned application schema is rejected

- **WHEN** the server starts against a database with Workbench application
  tables but no current schema marker
- **THEN** startup fails without applying schema DDL
- **AND** the error names the found version as `unversioned` and the expected
  version
- **AND** the error says Workbench does not migrate schemas and the database
  must be dropped and recreated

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

### Requirement: Durable tenancy storage

The system SHALL persist orgs, memberships, invites and API tokens in the
SQLite database under `WORKBENCH_DATA_DIR`, alongside projects and attempts.

A stored org SHALL retain its id, slug, name, creator, timestamps and deletion
marker. A stored membership SHALL retain its org, subject, username, role and
creation time. A stored invite SHALL retain its org, invited role, token hash,
creator, expiry, and redemption actor and time. A stored token SHALL retain its
owner subject, name, token hash, creation time and revocation time.

The schema SHALL be created when missing, with a unique constraint on org slug,
on the membership pair of org and subject, and on token hash. The system SHALL
NOT import tenancy data from any earlier layout.

#### Scenario: Membership survives a restart

- **WHEN** an org and a membership are created, the server restarts on the same
  data directory
- **THEN** the member still sees the org in `GET /api/orgs`
- **AND** the role is unchanged

#### Scenario: A revoked token stays revoked

- **WHEN** a token is revoked and the server restarts
- **THEN** presenting it still returns `401`

#### Scenario: A fresh data directory has the tables

- **WHEN** the server starts with an empty `WORKBENCH_DATA_DIR`
- **THEN** the schema includes orgs, memberships, invites and tokens
- **AND** no org exists until one is created

### Requirement: Deleted orgs keep their records

Soft-deleting an org SHALL keep its memberships, invites and projects. Tenancy
reads for a deleted org SHALL return `404`.

#### Scenario: A deleted org is not listed

- **WHEN** an owner deletes an org with no live project
- **THEN** `GET /api/orgs` no longer contains it
- **AND** its membership and invite rows remain stored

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

### Requirement: Durable decision records

Decision fields, evidence, attempt references, per-decision member seen versions, and answer events SHALL be stored in the same factory database as projects, attempts, and boards.

#### Scenario: Decision and audit history survive restart

- **WHEN** a decision is filed, answered, and the server restarts
- **THEN** its work-item fields and answer state are unchanged
- **AND** its append-only answer event and actor attribution remain readable

#### Scenario: Fresh schema includes decision storage

- **WHEN** the server starts against a fresh database
- **THEN** decision fields, member seen-version rows, and answer-event storage are available without a migration

### Requirement: Decision storage is project-scoped and atomic

Decision rows and events SHALL retain project and org scope. Filing, deduplication, evidence append, answering, event creation, and bulk answers SHALL each be atomic. The fresh database schema SHALL include the decision records without a migration, backfill, or dual read.

#### Scenario: Invalid bulk answer writes nothing

- **WHEN** one item in a bulk answer is inaccessible or invalid
- **THEN** no decision or answer event in the batch is changed or created

#### Scenario: Cross-project references are rejected

- **WHEN** a decision or event references work from another project
- **THEN** the write is rejected and no invalid reference is stored

### Requirement: Workflow gate state survives process restarts

The store SHALL persist org gate policy, project overrides, attempt gate checkpoints, and the link between each gate decision and its attempt. A decision answer and its resulting attempt transition SHALL commit atomically. No policy, answer, or checkpoint state SHALL depend only on process memory.

#### Scenario: Read policy after reconnect
- **WHEN** the store reconnects after org policy and project overrides were saved
- **THEN** it returns the same policy and effective settings

#### Scenario: Read a waiting gate after reconnect
- **WHEN** the store reconnects while an attempt is awaiting a gate
- **THEN** it returns the awaiting state, decision link, staged deployment when present, and resume checkpoint

#### Scenario: Answer and resume commit together
- **WHEN** an authorized reviewer proceeds at a gate
- **THEN** the decision answer and transition to `queued` are committed together
- **AND** neither change is visible without the other

#### Scenario: Failed answer transaction changes nothing
- **WHEN** a gate answer cannot update both decision and attempt
- **THEN** the transaction rolls back
- **AND** the decision stays open and the attempt stays awaiting

### Requirement: Persist project customer contacts

The store SHALL persist customer contacts under one project with an optional display label and a validated preferred language tag. A contact id SHALL be unique within its project.

#### Scenario: Keep contacts project-scoped
- **WHEN** a caller reads a contact through another project
- **THEN** the store returns not found and exposes no contact data

### Requirement: Persist immutable customer sheet snapshots

The store SHALL persist each sheet's project, contact, language, creation and expiry times, captured decision content, and optional intake profile reference. The sheet's decision set and captured content SHALL remain unchanged after creation.

#### Scenario: Preserve the captured questions
- **WHEN** a decision changes after a sheet is created
- **THEN** reading the sheet returns the captured question and option text

### Requirement: Persist revocable signed-link state

The store SHALL persist only a cryptographic digest of each signed link credential, its sheet id, expiry, revocation state, and rate-limit counters. The raw credential SHALL be returned only when the link is issued.

#### Scenario: Do not return a stored link credential
- **WHEN** an org member later reads sheet or link metadata
- **THEN** the response contains no raw link credential

#### Scenario: Revoke a link
- **WHEN** an org member revokes a sheet link
- **THEN** the store rejects that link on the next public request

### Requirement: Persist intake results without uploaded files

The store SHALL persist the intake profile, submission timestamp, content digest, CSV header, row count, and produced data-gap decision ids. It SHALL NOT persist the uploaded CSV bytes or cell contents.

#### Scenario: Read a completed intake
- **WHEN** an org member reads intake status
- **THEN** the result includes its digest, header, row count, and produced decision ids without file contents

### Requirement: Use the fresh schema path

Customer-loop persistence SHALL use the repository's fresh-database schema path and one schema version update. The implementation SHALL NOT add a legacy audience alias, dual read, or data migration.

#### Scenario: Initialize a fresh database
- **WHEN** the current schema initializes an empty database
- **THEN** all customer-loop tables and constraints are created by the current schema batch
