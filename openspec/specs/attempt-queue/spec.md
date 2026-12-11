# attempt-queue Specification

## Purpose
Hands queued attempts to workers from durable storage, so a queue survives a
restart, keeps one project's attempts in order without serializing every
project, and works with more than one process claiming work.

## Requirements

### Requirement: Queue membership is durable state

Submitting an attempt SHALL record it as `queued` in durable storage before any
work starts. Queue membership SHALL be derived from the stored stage rather than
from process memory, so any process reading the database sees the same queue, and
a queued attempt SHALL remain queued across process restarts.

#### Scenario: A submitted attempt is durable before it runs

- **WHEN** an attempt is submitted and the response is returned
- **THEN** the stored attempt has stage `queued`
- **AND** the queued attempt is present in storage even if no worker has started it

#### Scenario: Queued work survives a restart

- **WHEN** attempts are submitted for several projects, the process stops before
  they start, and a new process starts on the same database
- **THEN** those attempts are still `queued` after startup
- **AND** they run without a new submission

### Requirement: Claims are atomic and exclusive

The dispatcher SHALL claim a queued attempt atomically, so one attempt is never
executed by two workers. A successful claim SHALL transition the attempt out of
`queued` in the same operation that removes it from the claimable set, so a
crash during a claim leaves a running attempt that restart recovery can fail,
never an attempt left ambiguously queued.

#### Scenario: Two workers cannot run one attempt

- **WHEN** two workers attempt to claim from a queue containing a single
  claimable attempt at the same time
- **THEN** exactly one claim succeeds
- **AND** the attempt executes once

#### Scenario: A crashed claim is not retried as queued

- **WHEN** a worker claims an attempt and stops before finishing it
- **THEN** the attempt is no longer `queued`
- **AND** restart recovery marks it `failed` rather than running it again

### Requirement: Per-project exclusivity and ordering

An attempt SHALL run only while no other attempt on the same project is in a
running stage (`generating`, `building`, or `deploying`). Claimable attempts on
one project SHALL be started in submission order. A project that already has a
running attempt SHALL be skipped when choosing the next claim, not block
dispatch to other projects. Multiple attempts MAY be queued on one project while
an earlier one runs.

#### Scenario: A second attempt waits for the first

- **WHEN** two attempts are queued on one project and a third on another project
- **THEN** the first attempt starts, and the third may start at the same time
- **AND** the second attempt does not start until the first reaches a terminal stage

#### Scenario: Order is preserved within a project

- **WHEN** three attempts are queued on one project before any starts
- **THEN** they start in the order they were submitted

### Requirement: Dispatch concurrency is bounded

The system SHALL limit how many attempts run concurrently across all projects to
a configurable maximum. Attempts beyond the limit SHALL remain `queued` and run
as capacity becomes available.

#### Scenario: Excess work waits instead of running

- **WHEN** the number of queued attempts exceeds the configured concurrency limit
- **THEN** at most that many attempts are in running stages at once
- **AND** the rest stay `queued`

### Requirement: Wakeups do not gate correctness

Enqueuing an attempt SHALL wake an idle worker so dispatch does not wait for a
poll interval. Dispatch SHALL remain correct when a wakeup is missed, delivered
twice, or arrives with no listener, so a periodic claim SHALL recover any attempt
a lost wakeup would otherwise strand.

#### Scenario: A missed wakeup is recovered

- **WHEN** an attempt is queued while no worker is listening for wakeups
- **THEN** the attempt is claimed by a later dispatch cycle
- **AND** it reaches a terminal stage

### Requirement: Waiting attempts are not claimable

Attempts in an `awaiting_*` state SHALL remain durable but SHALL NOT be claimable by workers or count as running work for per-project dispatch. A project may run a later queued attempt only after the waiting attempt reaches a terminal state.

#### Scenario: Worker skips a waiting attempt
- **WHEN** a project has an attempt awaiting a gate and another attempt queued
- **THEN** the waiting attempt is not claimed again
- **AND** the queued attempt remains blocked by the project's waiting attempt

### Requirement: An allowing gate answer requeues an attempt

An authorized `proceed` answer SHALL atomically move its waiting attempt to `queued` with its resume checkpoint intact. The queue SHALL wake a worker after the transaction commits. A `stop` answer SHALL make the attempt terminal and SHALL NOT enqueue it.

#### Scenario: Proceed returns attempt to the queue
- **WHEN** a reviewer answers `proceed` on a waiting attempt
- **THEN** the attempt becomes claimable as `queued`
- **AND** its next claim resumes from the saved checkpoint

#### Scenario: Stop does not enqueue
- **WHEN** a reviewer answers `stop` on a waiting attempt
- **THEN** the attempt becomes `failed`
- **AND** workers cannot claim it

### Requirement: Restart recovery preserves waiting attempts

If the process restarts while an attempt is awaiting a gate, recovery SHALL preserve its awaiting state, checkpoint, and open decision. Recovery SHALL NOT treat a waiting attempt as interrupted work, silently answer the decision, or requeue it before a verdict.

#### Scenario: Restart during a gate wait
- **WHEN** a process restarts while an attempt is awaiting a gate
- **THEN** the attempt remains in its `awaiting_*` state with the same checkpoint
- **AND** the open gate decision remains visible and unanswered
- **AND** a later `proceed` answer requeues the attempt
