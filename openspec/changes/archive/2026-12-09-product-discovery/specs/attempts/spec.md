# Spec Delta

## MODIFIED Requirements

### Requirement: Attempt pipeline stages

An attempt SHALL move through `queued`, `specifying`, `generating`, `building`,
`deploying`, and `deployed`, or terminate in `failed`. Each transition SHALL
append a log line with a timestamp and update the attempt's `updated_at`.
`deployed` and `failed` SHALL be terminal and SHALL NOT be followed by another
stage.

`specifying` SHALL render the attempt's discovery revision into `SPEC.md` and
commit it through the repository before `generating` starts. A failure in
`specifying` SHALL end the attempt in `failed` and SHALL NOT start generation.
The factory SHALL own `SPEC.md` and overwrite any existing file on the attempt
branch.

#### Scenario: Successful attempt reaches deployed

- **WHEN** an attempt is started with a valid prompt and all adapters succeed
- **THEN** the attempt's stage becomes `deployed`
- **AND** its logs contain an entry for each stage transition, including
  `specifying`
- **AND** its `deployment` reports the adapter name, target, and the project's
  stable deployment URL

#### Scenario: Spec writing fails

- **WHEN** the spec writer fails during `specifying`
- **THEN** the attempt's stage becomes `failed`
- **AND** its `error` names the spec failure
- **AND** `generating` is never recorded

#### Scenario: Factory replaces the attempt spec

- **WHEN** an attempt branch already contains a `SPEC.md` file and the factory
  enters `specifying`
- **THEN** the factory replaces that file with the spec for the current attempt
- **AND** the replaced contents are not carried into the new spec

#### Scenario: Failed attempt records the error

- **WHEN** an adapter fails during an attempt
- **THEN** the attempt's stage becomes `failed`
- **AND** its `error` field contains the failure message
- **AND** its `deployment` is absent
- **AND** no later stage is recorded after `failed`

## ADDED Requirements

### Requirement: Attempt discovery snapshot

Every attempt SHALL record the discovery revision it was built from in a
`discovery_revision` field holding that revision's counter, set when the attempt
is created. Starting an attempt SHALL create a revision snapshot of the
project's working set and record it.

The field SHALL be returned by `GET /api/projects/:id/attempts` and
`GET /api/attempts/:id`, and SHALL remain the same for the life of the attempt
even when the working set changes later.

#### Scenario: An attempt pins the working set

- **WHEN** a project holds one persona and one story and an attempt is started
- **THEN** the attempt's `discovery_revision` names a revision counter
- **AND** that revision's snapshot contains the persona and the story
- **AND** creating a second story afterwards does not change the attempt's
  revision

#### Scenario: An empty working set still yields a revision

- **WHEN** an attempt is started on a project with no persona, story or job
- **THEN** the attempt is created with a `discovery_revision`
- **AND** its revision snapshot is empty
