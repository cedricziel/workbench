# Spec Delta

## ADDED Requirements

### Requirement: Queue admission reserves model budget
When sandboxed generation is enabled, queue admission SHALL reserve the configured maximum token budget for the new attempt against its org and project monthly budgets before recording the attempt as queued. The reservation and queued attempt SHALL be committed atomically. Admission SHALL reject the request without creating an attempt when any applicable budget is exhausted.

#### Scenario: Attempt fits all budgets
- **WHEN** an attempt is submitted while its attempt, project, and org budgets have capacity
- **THEN** the attempt and its budget reservation are stored atomically
- **AND** the attempt is queued

#### Scenario: Org budget is exhausted
- **WHEN** an attempt is submitted after its org budget is exhausted
- **THEN** the request is rejected with a budget error
- **AND** no attempt or reservation is created

#### Scenario: Concurrent submissions cannot over-reserve
- **WHEN** concurrent submissions compete for the last available org or project budget
- **THEN** only submissions that fit within the remaining budget are queued

### Requirement: Queue reservations are reconciled
The system SHALL release a queued attempt's reservation if the attempt is cancelled or cannot start. After a run, it SHALL reconcile the reservation to actual metered usage and release the unused amount. A failed run SHALL retain any completed usage records.

#### Scenario: Queued attempt never starts
- **WHEN** a queued attempt is cancelled before generation
- **THEN** the system releases its reserved budget

#### Scenario: Run uses less than its reservation
- **WHEN** an attempt completes with usage below its reservation
- **THEN** the system records actual usage
- **AND** releases the unused reservation

#### Scenario: Run fails after model use
- **WHEN** an attempt fails after the gateway records model usage
- **THEN** the system retains the usage records
- **AND** releases any remaining reservation
