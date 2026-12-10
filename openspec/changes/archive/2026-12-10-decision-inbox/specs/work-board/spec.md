# Spec Delta

## ADDED Requirements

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
