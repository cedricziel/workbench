# Spec Delta

## ADDED Requirements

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
