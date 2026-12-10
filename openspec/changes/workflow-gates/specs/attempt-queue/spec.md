# Spec Delta

## ADDED Requirements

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
