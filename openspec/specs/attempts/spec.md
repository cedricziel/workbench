# attempts Specification

## Purpose
Defines attempts: build runs started on an existing project, their pipeline
stages, logs, retrieval, isolation, and failure behavior.

## Requirements

### Requirement: Starting an attempt

The system SHALL expose `POST /api/projects/:id/attempts` accepting a JSON
object with a required non-empty `prompt`. A successful request SHALL return
`201` with a new attempt whose `project_id` is the target project and whose
stage is `queued`. The attempt SHALL run asynchronously and the response SHALL
return before generation completes.

#### Scenario: Start an attempt on an existing project

- **WHEN** a client posts `{"prompt":"add a contact page"}` to
  `/api/projects/:id/attempts` for an existing project
- **THEN** the response is `201` with an attempt containing a UUID `id`, the
  project's `project_id`, the prompt, stage `queued`, and an initial log entry

#### Scenario: Reject an empty prompt

- **WHEN** a client posts a prompt that is empty or only whitespace
- **THEN** the response is `400` with a JSON `error` field
- **AND** no attempt is created

#### Scenario: Reject an unknown project

- **WHEN** a client posts to `/api/projects/:id/attempts` with an id that is not
  a known project
- **THEN** the response is `404` with a JSON `error` field
- **AND** no attempt is created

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

### Requirement: Attempt retrieval and listing

The system SHALL expose `GET /api/projects/:id/attempts`, returning that live
project's attempts newest first, and `GET /api/attempts/:id`, returning one
attempt by UUID when its project is live. Listing SHALL NOT include attempts
from other projects or from soft-deleted projects.

#### Scenario: Attempts are isolated per project

- **WHEN** an attempt is started on project A and another on project B
- **THEN** `GET /api/projects/:id/attempts` for A returns only A's attempt
- **AND** the same call for B returns only B's attempt

#### Scenario: Poll one attempt by id

- **WHEN** a client calls `GET /api/attempts/:id` with an attempt id
- **THEN** the response is `200` with that attempt, including its current stage,
  logs, error, and deployment
- **WHEN** the id is unknown
- **THEN** the response is `404` with a JSON `error` field
- **WHEN** the id is not a UUID
- **THEN** the response is `400` with a JSON `error` field

#### Scenario: Attempts of a deleted project are hidden

- **WHEN** a project with attempts is soft-deleted
- **THEN** `GET /api/projects/:id/attempts` returns `404`
- **AND** `GET /api/attempts/:id` for one of its attempts returns `404`
- **AND** the attempt rows remain stored for a future restore

### Requirement: Attempts belong to exactly one project

Every attempt SHALL have a `project_id` that refers to an existing project.
Attempts SHALL NOT be creatable without a project, and an attempt's
`project_id` SHALL NOT change after creation.

#### Scenario: No projectless request path

- **WHEN** a client posts a prompt to any endpoint other than
  `/api/projects/:id/attempts`
- **THEN** no attempt is created

#### Scenario: Attempt keeps its project

- **WHEN** an attempt is read after later attempts have been started on other
  projects
- **THEN** its `project_id` still refers to the project it was started on

### Requirement: Same-project attempts are serialized

Attempts on the same project SHALL execute one at a time in submission order.
An attempt SHALL NOT write to the project's repository, publish a deployment, or
observe a partially generated tree while another attempt on the same project is
running. Attempts on different projects MAY run concurrently.

#### Scenario: Concurrent submissions on one project

- **WHEN** two attempts are submitted to the same project before the first
  completes
- **THEN** the second attempt performs no repository or deployment work until
  the first attempt has finished
- **AND** the second attempt deploys after the first, so the published app
  reflects the newer prompt

### Requirement: Attempts do not disturb other attempts

Starting a new attempt SHALL NOT alter the stored record of a previous attempt.
Previous attempts retain their own stage, logs, error, deployment, and prompt.

#### Scenario: History is append-only

- **WHEN** a first attempt on a project has reached `deployed` and a second
  attempt is started
- **THEN** the first attempt's stage, logs, and deployment are unchanged
- **AND** the project's attempt list contains both attempts newest first

### Requirement: Attempts may be linked to a work item

An attempt SHALL be able to carry a `work_item_id` and an `origin_stage_id`,
both null for attempts submitted directly through the existing project
endpoint. An attempt started from a work item SHALL report the item id and the
stage the item occupied when the attempt was created. The attempt's prompt
SHALL come from the item.

A work item SHALL NOT have more than one attempt in `queued`, `generating`,
`building`, or `deploying` at a time. A second start SHALL be refused with a
JSON `error` field rather than creating a duplicate attempt. When the linked
attempt reaches a terminal stage, the link SHALL remain on the attempt record.

#### Scenario: Unlinked attempts stay compatible

- **WHEN** a client submits an attempt through the project attempt endpoint
- **THEN** the attempt is created with null `work_item_id` and
  `origin_stage_id`
- **AND** its behavior is unchanged

#### Scenario: Linked attempt records its origin

- **WHEN** an attempt is started from a work item in `In progress`
- **THEN** the attempt reports the work item id
- **AND** it reports `In progress` as its origin stage

#### Scenario: One active attempt per item

- **WHEN** a work item already has a queued attempt and another start is
  requested
- **THEN** the second request fails with a JSON `error` field
- **AND** only the original attempt exists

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

### Requirement: Structured decision attempt results

An agent result SHALL include schema-validated `decisions` and `spec_mismatches` arrays, including empty arrays when there are no entries. A malformed entry or an agent-supplied answer SHALL reject the complete result before any entry is filed.

#### Scenario: File decisions from a completed agent result

- **WHEN** an agent result contains valid decisions or spec mismatches
- **THEN** each entry is retained in the attempt result and filed as a decision work item linked to that attempt

#### Scenario: Reject malformed results atomically

- **WHEN** either result array contains an invalid entry or an entry attempts to set an answer
- **THEN** the result records a validation error
- **AND** no entries from either array are filed
- **AND** the attempt retains its structured result and continues through build and deployment

### Requirement: Decision attempt subject deduplication

The factory SHALL deduplicate open entries within a project by kind and subject. The kind SHALL be part of every subject key: scenario id when present, otherwise discovery-record id, otherwise the normalized question. The normalized subject, including kind, SHALL be stored as a SHA-256 hex digest. It SHALL append duplicate evidence. Answered decisions SHALL remain closed; later occurrences SHALL link to the earlier decision.

#### Scenario: Merge duplicate evidence

- **WHEN** two attempts file the same open subject in one project
- **THEN** one open decision remains with evidence linked to both attempts

#### Scenario: Keep project subjects separate

- **WHEN** two projects file the same scenario id or normalized question and kind
- **THEN** each project has a separate decision

#### Scenario: Keep answered decisions closed

- **WHEN** an agent files a subject with a prior answered decision
- **THEN** a new open decision is created and retains a link to the earlier answer

### Requirement: Spec mismatches are candidates

A spec mismatch SHALL be filed with the agent's supplied evidence and SHALL NOT be described as an independently verified specification comparison.

#### Scenario: File a reported mismatch

- **WHEN** an agent result reports a mismatch with evidence
- **THEN** the decision record identifies it as a candidate and retains that evidence

### Requirement: Attempts can wait at workflow gates

Attempts SHALL support `awaiting_spec`, `awaiting_preview`, `awaiting_promote`, and `awaiting_operator_review` states. These states SHALL be non-terminal and SHALL expose the current gate decision with the attempt. A waiting attempt SHALL not run another pipeline stage until its gate is answered.

#### Scenario: Read a waiting attempt
- **WHEN** a client reads an attempt paused at a gate
- **THEN** the attempt reports its `awaiting_*` state and linked gate decision
- **AND** it has no terminal error

#### Scenario: Waiting attempt does not advance
- **WHEN** an attempt is awaiting a gate and no verdict has been recorded
- **THEN** no later pipeline stage runs

### Requirement: Gate continuation resumes at the saved checkpoint

When a gate is answered with `proceed`, the attempt SHALL resume after the completed checkpoint. Resuming SHALL NOT rerun a completed spec-writing, generation, build, or staging stage. A gate answer of `stop` SHALL transition the attempt to `failed`, preserve its gate decision and answer history, and record a gate-stop reason.

#### Scenario: Resume after spec approval
- **WHEN** a spec-gated attempt is answered `proceed`
- **THEN** it continues with generation using the already written `SPEC.md`
- **AND** it does not call the spec writer again

#### Scenario: Resume after a staged-candidate gate
- **WHEN** a preview, operator-review, or promote gate is answered `proceed`
- **THEN** the attempt continues from the saved staged deployment
- **AND** it does not regenerate, rebuild, or stage the same candidate again

#### Scenario: Stop at a gate
- **WHEN** a gate answer is `stop`
- **THEN** the attempt becomes `failed`
- **AND** its error and logs identify the gate that stopped it
