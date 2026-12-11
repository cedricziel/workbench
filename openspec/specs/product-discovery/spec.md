# product-discovery Specification

## Purpose

TBD - created by archiving change product-discovery. Update Purpose after archive.

## Requirements

### Requirement: Org persona library

The system SHALL store personas per org. A persona SHALL belong to exactly one
org and SHALL be readable by every member of that org. Any member MAY create,
update and archive personas in their own org.

A request naming an org the caller is not a member of SHALL return `404`. A
persona SHALL never be visible to, or usable by, a project in another org.

Every write SHALL record the calling member's subject: `created_by` when the
record is created and `updated_by` on every accepted update. The subject SHALL
come from the authenticated identity, never from the request body.

#### Scenario: Create a persona in the org library

- **WHEN** a member posts a valid persona to `/api/orgs/:org_id/personas`
- **THEN** the response is `201` with the persona, `version` equal to `1`,
  `origin` equal to `human` when the request is a direct call, and
  `archived_at` null
- **AND** `GET /api/orgs/:org_id/personas` returns it

#### Scenario: A persona is not visible outside its org

- **WHEN** a member of another org calls
  `GET /api/orgs/:org_id/personas/:id` with the persona's id
- **THEN** the response is `404` with a JSON `error` field

### Requirement: Persona record and validation

A persona SHALL have a `name`, a `role`, and the lists `goals`, `pains` and
`constraints`, plus `created_by` and `updated_by` subjects. `name` and `role`
SHALL be required, non-empty and at most 80 and 120 characters. Each list SHALL
default to empty, hold at most 20 entries, and each entry SHALL be non-empty and
at most 200 characters. Unknown fields and invalid types SHALL return `400`
without writing.

#### Scenario: Reject a persona without a role

- **WHEN** a member posts a persona with an empty `role`
- **THEN** the response is `400` with a JSON `error` field
- **AND** the library is unchanged

#### Scenario: Empty lists are valid

- **WHEN** a member posts a persona with only `name` and `role`
- **THEN** the response is `201` with `goals`, `pains` and `constraints` equal to
  empty arrays

### Requirement: Persona versions and optimistic updates

Every persona SHALL carry an integer `version`, starting at `1`. Every accepted
update SHALL store the previous content as an immutable version and increment
`version` by one.

An update SHALL require the `base_version` the caller started from. When it does
not equal the current version the response SHALL be `409` with a JSON `error`
field and the current persona, and nothing SHALL be written.

A stored version SHALL be readable unchanged at
`GET /api/orgs/:org_id/personas/:id/versions/:version`.

#### Scenario: Update bumps the version and keeps the old one

- **WHEN** a member updates a persona at version `2` with `base_version` `2`
- **THEN** the response is `200` with `version` equal to `3`
- **AND** reading version `2` still returns the previous content

#### Scenario: A stale update is rejected

- **WHEN** two members read version `2` and the first updates it to version `3`
- **AND** the second updates with `base_version` `2`
- **THEN** the second response is `409` with the current persona at version `3`
- **AND** version `4` does not exist

### Requirement: Persona archive

Archiving a persona SHALL set `archived_at` and SHALL keep every version and
every revision that pinned it. An archived persona SHALL NOT be attachable to a
roster and SHALL NOT appear in roster suggestions.

Archiving SHALL be rejected with `409` while the persona is on the roster of a
project with `deleted_at` null, naming the projects. A persona is removed from a
roster by detaching it first. Roster entries of soft-deleted projects SHALL NOT
block an archive.

#### Scenario: Archive an unattached persona

- **WHEN** a member deletes a persona that is on no roster
- **THEN** the response is `200` with a non-null `archived_at`
- **AND** the persona no longer appears in `GET /api/orgs/:org_id/personas`

#### Scenario: Archive a persona in use

- **WHEN** a member deletes a persona that is on the roster of one live project
- **THEN** the response is `409` with an error naming that project
- **AND** the persona remains live

#### Scenario: A deleted project does not pin the library

- **WHEN** the only project using a persona is soft-deleted
- **THEN** archiving the persona succeeds
- **AND** the deleted project's revision still renders the persona

### Requirement: Project roster

A project SHALL attach personas from its org library as its roster. Each roster
entry SHALL pin a persona at one of its versions. Attaching SHALL accept a
persona id and an optional version, defaulting to the persona's current version,
and SHALL replace an existing pin when the persona is already attached.

A persona from another org, an unknown persona, or an archived persona SHALL
return `404`, `404` and `409` respectively. Attaching the same persona twice
with the same version SHALL be idempotent.

Detaching SHALL be rejected with `409` while a live story or job of that project
references the persona, naming the count. Stories and jobs of a soft-deleted
project SHALL NOT block a detach.

#### Scenario: Attach a persona at its current version

- **WHEN** a member posts a persona id to `/api/projects/:id/roster`
- **THEN** the response is `201` with the entry, its persona and the pinned
  version
- **AND** `GET /api/projects/:id/discovery` includes the persona on the roster

#### Scenario: Detach a persona with stories

- **WHEN** a member deletes a roster entry whose persona has one live story
- **THEN** the response is `409` with an error naming the story count
- **AND** the roster is unchanged

#### Scenario: Re-pin a persona to a newer version

- **WHEN** a member posts a roster entry for an attached persona at a newer
  version
- **THEN** the response is `200` and the pinned version is the newer one
- **AND** the roster has one entry for that persona

### Requirement: User stories

A user story SHALL belong to one project and reference a persona on that
project's roster. It SHALL have a `title` of at most 120 characters, the
required fields `as_a`, `i_want` and `so_that`, at least one non-empty
acceptance criterion, a `priority` of `must`, `should` or `could`, and
`created_by` and `updated_by` subjects.

A story referencing a persona that is not on the roster SHALL return `409`.
Creating a story beyond the configured per-project limit SHALL return `409`.
Archiving SHALL set `archived_at` and SHALL NOT delete the row.

#### Scenario: Create a story for a roster persona

- **WHEN** a member posts a story naming a persona on the roster with one
  acceptance criterion
- **THEN** the response is `201` with the story and `priority` `should` when
  omitted
- **AND** the story appears in `GET /api/projects/:id/discovery`

#### Scenario: Reject a story without criteria

- **WHEN** a member posts a story with an empty acceptance criteria array
- **THEN** the response is `400` with a JSON `error` field
- **AND** no story is created

#### Scenario: Reject a story for a persona off the roster

- **WHEN** a member posts a story naming a live persona that is not on the
  project's roster
- **THEN** the response is `409` with a JSON `error` field

### Requirement: Jobs to be done

A job SHALL belong to one project and MAY reference a persona on the roster. It
SHALL have the required non-empty fields `situation`, `motivation` and
`outcome`, an optional `workaround`, and `created_by` and `updated_by`
subjects. Archiving SHALL set `archived_at`.

#### Scenario: Create a job with a persona

- **WHEN** a member posts a job with a roster persona
- **THEN** the response is `201` with the job
- **AND** the job appears in `GET /api/projects/:id/discovery`

#### Scenario: Create a job without a persona

- **WHEN** a member posts a job with no `persona_id`
- **THEN** the response is `201` with `persona_id` null

#### Scenario: Reject a job naming a persona off the roster

- **WHEN** a member posts a job naming a persona that is not on the roster
- **THEN** the response is `409` with a JSON `error` field

### Requirement: Working set and discovery revisions

The working set of a project SHALL be its roster entries with pinned versions,
its live stories and its live jobs. It SHALL be readable at
`GET /api/projects/:id/discovery` together with the newest revision summary.

A discovery revision SHALL be identified by its project and counter. The pair
SHALL be unique. A revision SHALL be an immutable snapshot of the working set,
with the counter that increases by one from the previous revision, the persona
versions it pinned, a `digest` of the snapshot in canonical order, a
`created_by`, and `approved_at` and `approved_by` when approved.

The digest SHALL depend only on the snapshot content in canonical order, not on
JSON key order or database row order, so two renders of the same working set
produce the same digest.

Revisions SHALL be created at exactly two moments: when an attempt is created,
and when a member approves. Revising the working set SHALL NOT create a
revision. Two revision creations racing for the same counter SHALL NOT both
succeed; the loser SHALL return `409` and write nothing.

#### Scenario: Edit the working set without creating a revision

- **WHEN** a member creates a story on a project with one revision
- **THEN** `GET /api/projects/:id/discovery/revisions` still returns one
  revision
- **AND** `GET /api/projects/:id/discovery` includes the new story

#### Scenario: Revisions are immutable

- **WHEN** a revision is created and the working set is edited afterwards
- **THEN** reading that revision returns the roster, stories and jobs it was
  created from

#### Scenario: Two attempts get distinct revisions

- **WHEN** two attempts are created on the same project without an edit between
  them
- **THEN** each attempt's `discovery_revision` is a different counter
- **AND** both revisions have the same digest

#### Scenario: A racing revision loses cleanly

- **WHEN** two requests create a revision for the same project at the same
  counter
- **THEN** one succeeds and the other returns `409`
- **AND** the project holds one revision at that counter

### Requirement: Revision approval

Any member of the org MAY approve a project's working set at
`POST /api/projects/:id/discovery/revisions`. Approval SHALL be an HTTP
operation performed by a person and SHALL NOT be exposed as an MCP tool, so the
assistant cannot approve a revision it just wrote. Approval SHALL create a
revision with the caller as `approved_by` from the caller's identity and the
current server time as `approved_at`.

Approval SHALL be idempotent: when the working set's digest equals the digest of
the newest approved revision, that revision SHALL be returned with `200` and no
new revision SHALL be created.

Approving an empty working set SHALL return `409`.

#### Scenario: The assistant cannot approve

- **WHEN** any MCP client calls a tool named `approve_discovery`
- **THEN** the response is a JSON-RPC error
- **AND** no revision is approved

#### Scenario: Approve a working set

- **WHEN** a member approves a project with one persona, one story and one job
- **THEN** the response is `201` with a revision whose `approved_at` and
  `approved_by` are set
- **AND** the revision's counter is one greater than the previous revision

#### Scenario: Repeat approval does not create a revision

- **WHEN** a member approves twice without changing the working set
- **THEN** the second response is `200` with the first revision
- **AND** the revision count is unchanged

#### Scenario: Approve nothing

- **WHEN** a member approves a project with no roster, stories or jobs
- **THEN** the response is `409` with a JSON `error` field

### Requirement: Deterministic product intent block

The `specifying` stage SHALL render the attempt's revision into a
`## Product intent` block in `SPEC.md` before generation starts. The block SHALL
be byte-identical for the same revision and approval state.

The block SHALL list personas ordered by name, each with its role, goals, pains
and constraints; jobs ordered by persona name then situation; and stories
ordered by priority `must`, `should`, `could` then title, grouped under their
persona, with acceptance criteria numbered from one.

The block SHALL state the revision counter and either the approving actor and
time or that the revision is not approved. An empty working set SHALL still
produce the block with a line stating that no personas, stories or jobs are
recorded.

#### Scenario: Render a revision

- **WHEN** an attempt starts on a project whose working set holds one persona,
  one job and two stories
- **THEN** `SPEC.md` in the working tree contains a `## Product intent` block
- **AND** the block lists the persona with role, goals, pains and constraints
- **AND** the stories appear under that persona in priority order with numbered
  acceptance criteria

#### Scenario: An unapproved revision is marked

- **WHEN** an attempt starts on a working set that has never been approved
- **THEN** the block states that the revision is not approved

#### Scenario: Rendering is stable

- **WHEN** the same revision is rendered twice
- **THEN** both blocks are byte-identical

### Requirement: Discovery limits

The system SHALL read `WORKBENCH_MAX_PERSONAS_PER_ORG` (default `50`),
`WORKBENCH_MAX_STORIES_PER_PROJECT` (default `100`) and
`WORKBENCH_MAX_JOBS_PER_PROJECT` (default `40`) at startup. A non-integer or
zero value SHALL fail startup with an error naming the variable.

Exceeding a limit SHALL return `409` with an error naming the limit and its
configured value.

#### Scenario: A limit stops creation

- **WHEN** an org holds the maximum number of personas and a member creates one
  more
- **THEN** the response is `409` naming the personas-per-org limit
- **AND** no persona is created

#### Scenario: Limits are configurable

- **WHEN** the server starts with `WORKBENCH_MAX_STORIES_PER_PROJECT=2` and a
  project holds two stories
- **THEN** creating a third story returns `409`

### Requirement: Discovery HTTP surface

The system SHALL expose:

- `GET` and `POST /api/orgs/:org_id/personas`, where `GET` accepts optional
  `query` and `include_archived` parameters
- `GET`, `PATCH` and `DELETE /api/orgs/:org_id/personas/:id`
- `GET /api/orgs/:org_id/personas/:id/versions/:version`
- `GET` and `POST /api/projects/:id/roster`
- `DELETE /api/projects/:id/roster/:persona_id`
- `GET` and `POST /api/projects/:id/stories`, and `PATCH` and `DELETE`
  `/api/projects/:id/stories/:story_id`
- `GET` and `POST /api/projects/:id/jobs`, and `PATCH` and `DELETE`
  `/api/projects/:id/jobs/:job_id`
- `GET /api/projects/:id/discovery`
- `GET` and `POST /api/projects/:id/discovery/revisions`
- `GET /api/projects/:id/discovery/revisions/:counter`
- `POST /api/projects/:id/discovery/operations`

Every route SHALL return `404` for an unknown or foreign project or persona and
`400` for a malformed body.

#### Scenario: Read the working set

- **WHEN** a member calls `GET /api/projects/:id/discovery`
- **THEN** the response is `200` with the roster, live stories, live jobs, the
  newest revision summary and the newest approved revision summary

#### Scenario: Unknown project

- **WHEN** a member calls `GET /api/projects/:id/discovery` with an unknown id
- **THEN** the response is `404` with a JSON `error` field

### Requirement: Batch write operation

`POST /api/projects/:id/discovery/operations` SHALL accept an ordered
`operations` array of typed operations: `create_persona`, `update_persona`,
`archive_persona`, `attach_persona`, `detach_persona`, `create_story`,
`update_story`, `archive_story`, `create_job`, `update_job` and `archive_job`.

The batch SHALL be applied in one store transaction: either every operation
succeeds and the response is `200` with the number applied, the working-set
digest and the resulting working set, or the first failure aborts the batch,
nothing is written, and the response carries that operation's status and error.

Personas created through the batch SHALL record `origin` as `assistant`. Every
record created or updated by a batch SHALL record the calling member's subject
in `created_by` and `updated_by`.

An unknown operation name SHALL return `400`. An empty array SHALL return `400`.

#### Scenario: Apply a batch

- **WHEN** a caller posts a batch containing `create_persona`,
  `attach_persona` and `create_story` in that order
- **THEN** the response is `200` with three operations applied
- **AND** the working set contains the persona, the roster entry and the story

#### Scenario: A failing operation rolls the batch back

- **WHEN** a batch creates a persona and then creates a story for a persona off
  the roster
- **THEN** the response is `409`
- **AND** the persona from the first operation does not exist

### Requirement: Decision answers write discovery through an atomic batch

Typed discovery operations produced by an answer SHALL use the existing discovery batch validation and transaction rules. Writes SHALL record the answering member as the actor and SHALL leave discovery approval to the existing revision approval action.

#### Scenario: Apply a typed discovery answer

- **WHEN** a member answers with valid persona, story, or job operations
- **THEN** all operations apply in one discovery batch with the authenticated member attribution
- **AND** the resulting discovery revision remains subject to human approval

#### Scenario: Reject an invalid discovery answer

- **WHEN** one typed operation in an answer-derived batch is invalid
- **THEN** the batch applies no operations
- **AND** the answer remains uncommitted
