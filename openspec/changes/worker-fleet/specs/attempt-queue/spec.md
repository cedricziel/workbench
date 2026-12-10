# Spec Delta

## MODIFIED Requirements

### Requirement: Claims are atomic and exclusive

The control plane SHALL atomically lease a queued attempt to one worker, recording a lease expiry and fencing value with the transition out of `queued`. A lease SHALL not allow another worker to execute the same attempt concurrently. An expired lease SHALL be recovered according to the last durable stage checkpoint.

#### Scenario: Two workers cannot run one attempt

- **WHEN** two workers attempt to claim from a queue containing a single claimable attempt at the same time
- **THEN** exactly one lease succeeds
- **AND** the attempt executes once

#### Scenario: A crashed claim is not retried as queued

- **WHEN** a worker claims an attempt and stops before finishing it
- **THEN** the attempt remains out of the claimable set while the lease is active
- **AND** after expiry it is requeued from a safe checkpoint or failed when the outcome is uncertain

#### Scenario: Expired lease recovers from its durable checkpoint

- **WHEN** a worker lease expires during `specifying`, `generating`, or `building`
- **THEN** the control plane clears the lease and requeues the attempt from its latest accepted checkpoint
- **AND** a later worker can claim it

#### Scenario: Expired lease during an unsafe stage fails

- **WHEN** a worker lease expires after an operation whose outcome cannot be established from a durable checkpoint
- **THEN** the control plane marks the attempt `failed` with an expiry reason
- **AND** it does not blindly repeat the operation

### Requirement: Per-project exclusivity and ordering

An attempt SHALL run only while no other attempt on the same project is active or awaiting a workflow gate. Active leased stages SHALL be `specifying`, `generating`, or `building`; control-plane deployment work SHALL also reserve the project. Claimable attempts on one project SHALL be started in submission order. A project with an active or gate-waiting attempt SHALL be skipped without blocking other projects.

#### Scenario: A second attempt waits for the first

- **WHEN** two attempts are queued on one project and a third on another project
- **THEN** the first attempt starts, and the third may start at the same time
- **AND** the second attempt does not start until the first reaches a terminal stage

#### Scenario: Order is preserved within a project

- **WHEN** three attempts are queued on one project before any starts
- **THEN** they start in the order they were submitted

#### Scenario: Gate wait keeps the project reserved without a lease

- **WHEN** an attempt reaches an `awaiting_*` gate state
- **THEN** its worker lease is released
- **AND** a later attempt on that project remains unclaimable until the gate attempt reaches a terminal state

## ADDED Requirements

### Requirement: Lease expiry preserves the global concurrency bound

The control plane SHALL count unexpired leases and control-plane execution stages against the configured attempt concurrency limit. Expired leases SHALL stop counting only after the control plane recovers them.

#### Scenario: Worker loss does not free capacity before recovery

- **WHEN** a worker becomes unreachable but its lease has not expired
- **THEN** its attempt continues to count against the concurrency limit
- **AND** another attempt remains queued if the limit is reached

#### Scenario: Recovered lease returns capacity

- **WHEN** the control plane recovers an expired lease
- **THEN** the prior lease stops counting against concurrency
- **AND** eligible work may be leased within the configured limit

### Requirement: Queue recovery preserves gate checkpoints

An attempt in an `awaiting_*` state SHALL remain durable without a worker lease. An authorized `proceed` answer SHALL keep the gate checkpoint and return the attempt to the queue. A later worker SHALL resume from that checkpoint without repeating completed stages.

#### Scenario: Gate approval resumes with a new lease

- **WHEN** an authorized `proceed` answer resumes a gate-waiting attempt
- **THEN** the attempt returns to `queued` with its checkpoint intact
- **AND** a subsequent worker lease resumes at the recorded stage

#### Scenario: Server restart keeps a gate wait available

- **WHEN** the control plane restarts while an attempt is awaiting a gate
- **THEN** the attempt remains in its waiting state with no lease
- **AND** it resumes only after an authorized answer
