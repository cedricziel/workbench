# work-board Specification

## Purpose
Defines a per-project work board: configurable ordered stages, ordered work
items, and the rules that turn movement through a stage into factory work.

## Requirements

### Requirement: Stages are per-project and ordered

Every stage SHALL belong to exactly one live project and SHALL have a
non-empty name, a position, an `auto_start` flag, an optional
`on_success_stage_id`, and a non-negative `max_retries` budget. A project SHALL
always have at least one stage.

Stage lists SHALL be ordered by position, with insertion order breaking ties.
Creating a stage SHALL append it unless a position is supplied. Reordering a
stage SHALL move it to the requested index and renumber the project's stages
contiguously from zero. Stage names SHALL be trimmed and SHALL NOT be empty.

#### Scenario: Stages list in configured order

- **WHEN** a project has stages with positions 0, 1, and 2
- **THEN** the board returns them in that order
- **AND** the first stage has position 0 and the last has position 2

#### Scenario: Reorder a stage

- **WHEN** a client moves the stage at index 2 to index 0
- **THEN** the response lists that stage first
- **AND** the remaining stages keep their relative order with contiguous
  positions

#### Scenario: Reject an empty stage name

- **WHEN** a client creates or renames a stage with an empty or whitespace-only
  name
- **THEN** the request fails with a JSON `error` field
- **AND** no stage is created or changed

### Requirement: New projects seed a default board

Creating a project SHALL create three stages in this order:

1. `Backlog`, with `auto_start` false and no success target.
2. `In progress`, with `auto_start` true, `Done` as its success target, and a
   retry budget of 3.
3. `Done`, with `auto_start` false and no success target.

The seeded stages SHALL satisfy the same validation as user-created stages.

#### Scenario: Create a project seeds the board

- **WHEN** a project is created
- **THEN** its board contains exactly `Backlog`, `In progress`, and `Done`, in
  that order
- **AND** only `In progress` has `auto_start` true
- **AND** `In progress` routes success to `Done` with a retry budget of 3

### Requirement: Success routing is acyclic

A stage's `on_success_stage_id` SHALL be either absent or a stage in the same
project. The system SHALL reject a self-route and any edit that would close a
cycle in the project's success graph. The error SHALL identify the cycle.

Clearing a success target SHALL be allowed.

#### Scenario: Reject a two-stage cycle

- **WHEN** stage A routes success to stage B and a client sets stage B's
  success target to stage A
- **THEN** the request fails with a JSON `error` naming the cycle
- **AND** stage B keeps its previous success target

#### Scenario: Accept a linear route

- **WHEN** a client sets stage A's success target to stage B where B does not
  reach A through success targets
- **THEN** the update succeeds
- **AND** the board reports the new target

#### Scenario: Clear a success target

- **WHEN** a client sets `on_success_stage_id` to null
- **THEN** the update succeeds
- **AND** successful work in that stage stays in place

### Requirement: Work items carry durable, ordered fields

A work item SHALL belong to exactly one live project and one stage in that
project, and SHALL have:

- a non-empty title;
- an optional description, defaulting to an empty string;
- a priority of `low`, `normal`, `high`, or `urgent`, defaulting to `normal`;
- a list of free-form labels, trimmed and deduplicated, defaulting to empty;
- an optional assignee;
- a position within its stage;
- a non-negative retry count.

Creating an item SHALL append it to its stage unless a position is supplied.
Items SHALL be listed in position order, with insertion order breaking ties.
The item's stage SHALL be in the same project as the item.

#### Scenario: Create a work item

- **WHEN** a client creates an item titled `Add opening hours` in `Backlog`
- **THEN** the item appears at the end of `Backlog`
- **AND** its priority is `normal`, labels are empty, and retry count is zero

#### Scenario: Normalize labels

- **WHEN** a client creates an item with labels `[" ops ", "ops", "UI"]`
- **THEN** the stored labels are `["ops", "UI"]` in first-seen order

#### Scenario: Reject a cross-project stage

- **WHEN** a client creates an item in project A using a stage owned by project
  B
- **THEN** the request fails with a JSON `error` field
- **AND** no item is created

### Requirement: Moving work items resets retry and may start work

Moving a work item SHALL place it in the target stage at the requested index,
defaulting to the end of the stage, and SHALL renumber the source and target
stages contiguously. Moving within the same stage SHALL only reorder it.

A manual move SHALL reset the item's retry count. When the target stage has
`auto_start` true and the item has no active attempt, the move SHALL start an
attempt from the item. When an active attempt exists, the move SHALL NOT start
another one.

#### Scenario: Move a card between stages

- **WHEN** a client moves an item from `Backlog` to index 0 of `In progress`
- **THEN** the item is first in `In progress`
- **AND** the remaining items in both stages are renumbered without gaps

#### Scenario: Entering an auto-start stage starts work

- **WHEN** an item with no active attempt is moved into a stage with
  `auto_start` true
- **THEN** an attempt is queued for that item
- **AND** the attempt records the item's origin stage

#### Scenario: An active attempt blocks a second start

- **WHEN** an item with a queued or running attempt is moved into another
  auto-start stage
- **THEN** no second attempt is created
- **AND** the original attempt continues

### Requirement: Deleting a stage requires it to be empty

A stage SHALL NOT be deleted while it contains work items. A project's last
stage SHALL NOT be deleted. Deleting a stage SHALL clear any success targets
that referred to it.

#### Scenario: Non-empty stage is refused

- **WHEN** a client deletes a stage that still contains a work item
- **THEN** the request fails with a JSON `error` field
- **AND** the stage and its items remain

#### Scenario: Last stage is refused

- **WHEN** a client deletes the only stage in a project
- **THEN** the request fails with a JSON `error` field

#### Scenario: Success targets clear on delete

- **WHEN** a client deletes an empty stage that is another stage's success
  target
- **THEN** the stage is deleted
- **AND** the other stage's success target is cleared

### Requirement: Deleting a work item requires no active attempt

A work item SHALL NOT be deleted while it has a queued or running attempt.
Deleting an item SHALL leave its historical attempts stored and unlinked.

#### Scenario: Active item is refused

- **WHEN** a client deletes an item whose latest attempt is not terminal
- **THEN** the request fails with a JSON `error` field
- **AND** the item and attempt remain

#### Scenario: Historical attempts survive

- **WHEN** a client deletes an item whose attempts are terminal
- **THEN** the item is removed from the board
- **AND** its attempts remain readable by attempt id with no work-item link

### Requirement: Starting work from an item

The system SHALL expose a start action for a work item. Starting SHALL submit
an attempt whose prompt is the item's description, or its title when the
description is empty, and whose origin stage is the item's current stage. The
attempt SHALL be linked to the item. Starting SHALL reset the retry count.

Starting SHALL fail when the item already has a queued or running attempt.

Creating an item in an auto-start stage SHALL start it under the same rules.

#### Scenario: Start a card

- **WHEN** a client starts an item in `Backlog` with description `Add a menu`
- **THEN** a queued attempt is created with prompt `Add a menu`
- **AND** the attempt reports the item id and `Backlog` as its origin stage

#### Scenario: Title is the fallback prompt

- **WHEN** a client starts an item with an empty description and title
  `Fix the footer`
- **THEN** the attempt prompt is `Fix the footer`

#### Scenario: Start is refused while running

- **WHEN** a client starts an item that already has a queued or running attempt
- **THEN** the request fails with a JSON `error` field
- **AND** no second attempt is created

### Requirement: Completion routes and retries

When an attempt linked to a work item reaches `deployed`, the system SHALL
reset the item's retry count. If the item is still in the attempt's origin
stage and that stage has a success target, the item SHALL move to that target.
If the target stage has `auto_start` true, a new attempt SHALL start.

When a linked attempt fails, the system SHALL retry in place when all of the
following hold:

- the origin stage has `auto_start` true;
- the item is still in the origin stage;
- the item's retry count is below the origin stage's `max_retries`.

A retry SHALL increment the retry count before the replacement attempt is
queued. When the budget is exhausted, the item SHALL stay in place with its
latest attempt failed. The system SHALL NOT move a failed item to a separate
failure stage.

A manual move made while an attempt is running SHALL win: when the attempt
finishes, the system SHALL NOT route or retry the item.

#### Scenario: Success moves to the next stage

- **WHEN** an attempt in a stage with a success target deploys and the item is
  still in that stage
- **THEN** the item moves to the success target
- **AND** if the target auto-starts, a new attempt is queued

#### Scenario: Failure retries in place

- **WHEN** an auto-start stage with budget 3 has a failed attempt and retry
  count 0
- **THEN** the retry count becomes 1
- **AND** a replacement attempt is queued in the same stage

#### Scenario: Retry budget is exhausted

- **WHEN** a failed attempt's origin stage has retry count equal to its
  `max_retries`
- **THEN** no replacement attempt is queued
- **AND** the item stays in the stage with its latest attempt failed

#### Scenario: Manual move wins

- **WHEN** a person moves an item to another stage while its attempt is running
  and that attempt finishes
- **THEN** the item stays where the person put it
- **AND** no success route or retry moves it

### Requirement: Board read

The system SHALL expose `GET /api/projects/:id/board`, returning the project's
stages in order, each with its items in order. Each item SHALL include its
latest linked attempt, or null when it has none.

An unknown or soft-deleted project SHALL return `404` with a JSON `error` field.

#### Scenario: Read a board

- **WHEN** a client reads the board of a live project
- **THEN** the response contains every stage in order
- **AND** every stage contains its items in order
- **AND** each item reports its latest attempt stage when one exists

#### Scenario: Deleted project has no board

- **WHEN** a client reads the board of a soft-deleted project
- **THEN** the response is `404`
- **AND** no board content is returned

### Requirement: Work item detail

The system SHALL expose a read for one work item that returns the item and its
linked attempts newest first, including stage, logs, error, and deployment.
An item from another project or a soft-deleted project SHALL return `404`.

#### Scenario: Read item history

- **WHEN** a client reads an item that has two attempts
- **THEN** both attempts are returned with the newest first
- **AND** each attempt reports its stage and logs

### Requirement: Cross-project overview

The system SHALL expose `GET /api/overview`, returning every live project with
its stage counts, the number of items with a queued or running attempt, the
number of items needing attention, and its deployment URL.

An item needs attention when its latest attempt failed and it is not eligible
for an automatic retry. Soft-deleted projects SHALL NOT appear.

#### Scenario: Overview summarizes live work

- **WHEN** two live projects have items in different stages
- **THEN** the response lists both projects with per-stage counts
- **AND** it reports how many items are running and how many need attention
- **AND** each project reports its deployment URL

#### Scenario: Deleted projects are excluded

- **WHEN** a project is soft-deleted
- **THEN** it does not appear in the overview

### Requirement: Decision work-item kind

A project board SHALL support `decision` work items alongside ordinary work items. Decision-specific fields SHALL be present only for decision items. A decision SHALL remain on its project's board and SHALL NOT start factory work when created or moved.

#### Scenario: Render a decision beside ordinary work

- **WHEN** a project board contains a decision and ordinary work items
- **THEN** the board returns both in their configured stage and item order
- **AND** the decision includes its question, kind, evidence, options, optional default, blocking level, audience, affected records, answer state, and source attempt references
- **AND** a `spec-mismatch` is represented as an agent-reported candidate with evidence

#### Scenario: Creating a decision does not start work

- **WHEN** a decision is filed in a project's board
- **THEN** it remains a decision work item in a non-auto-start stage
- **AND** no attempt starts unless a member explicitly starts ordinary work

#### Scenario: Preserve decision fields on board updates

- **WHEN** a member edits or moves a decision work item
- **THEN** its evidence, options, audience, answer state, and provenance remain attached

### Requirement: Decision kind values

Decision work items SHALL use one of `direction`, `wording-drift`, `default-applied`, or `spec-mismatch` as their kind.

#### Scenario: Recognize supported decision kinds

- **WHEN** a decision is filed with a supported kind
- **THEN** the board retains that kind as structured data

### Requirement: Propagated code fixes use ordinary work items

A code-fix answer SHALL create an ordinary work item in a non-auto-start stage and link it to the originating decision and answer. Creating the item SHALL NOT start an attempt automatically.

#### Scenario: Create a code-fix item from an answer

- **WHEN** a member selects the code-fix action for a decision
- **THEN** the board contains one ordinary code-fix item with decision provenance
- **AND** no attempt starts until a member starts the item

### Requirement: Spec corrections use reviewable board work

A spec-change answer SHALL create a board item whose description identifies the requested spec delta and the decision evidence. The item SHALL remain ordinary work and SHALL NOT modify project files during answer handling.

#### Scenario: Request a spec delta

- **WHEN** a member selects the spec-change action for a decision
- **THEN** the board contains one work item describing the requested spec correction
- **AND** the system does not write a repository file as part of answering

### Requirement: Decision kind values include reconciliation conflicts

Decision work items SHALL use one of `direction`, `wording-drift`, `default-applied`, `spec-mismatch`, or `spec-conflict`. Agent-reported `spec-mismatch` candidates SHALL remain distinct from conflicts found by reconciliation.

#### Scenario: Preserve agent mismatch candidates

- **WHEN** an agent result files a `spec-mismatch` candidate
- **THEN** the board retains it as an agent-reported candidate with evidence

#### Scenario: File a reconciliation conflict

- **WHEN** reconciliation finds a deterministic disagreement
- **THEN** the board records the decision as `spec-conflict`
