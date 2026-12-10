# Spec Delta

## ADDED Requirements

### Requirement: Decision answer reports propagation output

A successful answer SHALL report typed produced references, including when propagation produced no action. The append-only answer event SHALL retain the result so later reads and retries return the same output.

#### Scenario: Answer produces a board item

- **WHEN** a member answers a decision and propagation creates a board item
- **THEN** the answer response and history identify the produced item by type and id

#### Scenario: Answer produces no propagation action

- **WHEN** a member answers a `direction` decision owned by workflow gates
- **THEN** the answer event records an explicit no-propagation result

### Requirement: Propagation failure does not create an answered decision

The answer and its propagation writes SHALL commit atomically. If a propagation write fails, the decision SHALL remain open and no answer event or partial output SHALL be stored.

#### Scenario: Discovery batch rejects an operation

- **WHEN** any operation in an answer-derived discovery batch is invalid
- **THEN** no discovery operation is applied
- **AND** the decision remains open without an answer event
