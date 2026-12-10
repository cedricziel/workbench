# Spec Delta

## ADDED Requirements

### Requirement: Durable decision records

Decision fields, evidence, attempt references, per-decision member seen versions, and answer events SHALL be stored in the same factory database as projects, attempts, and boards.

#### Scenario: Decision and audit history survive restart

- **WHEN** a decision is filed, answered, and the server restarts
- **THEN** its work-item fields and answer state are unchanged
- **AND** its append-only answer event and actor attribution remain readable

#### Scenario: Fresh schema includes decision storage

- **WHEN** the server starts against a fresh database
- **THEN** decision fields, member seen-version rows, and answer-event storage are available without a migration

### Requirement: Decision storage is project-scoped and atomic

Decision rows and events SHALL retain project and org scope. Filing, deduplication, evidence append, answering, event creation, and bulk answers SHALL each be atomic. The fresh database schema SHALL include the decision records without a migration, backfill, or dual read.

#### Scenario: Invalid bulk answer writes nothing

- **WHEN** one item in a bulk answer is inaccessible or invalid
- **THEN** no decision or answer event in the batch is changed or created

#### Scenario: Cross-project references are rejected

- **WHEN** a decision or event references work from another project
- **THEN** the write is rejected and no invalid reference is stored
