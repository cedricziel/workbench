# Spec Delta

## ADDED Requirements

### Requirement: Durable board state

Board stages and work items SHALL be stored durably in the same database as
projects and attempts. They SHALL survive a server restart with their order,
policy, retry count, and attempt links intact.

Every stage and item SHALL be scoped to a project. A soft-deleted project's
board SHALL be unreachable through the API while its rows remain stored.

#### Scenario: Board survives restart

- **WHEN** a server restarts with a project whose board has stages and items
- **THEN** the stages, items, positions, policies, and retry counts are
  unchanged
- **AND** linked attempts still report their work-item and origin-stage ids

#### Scenario: Deleted project hides its board

- **WHEN** a project is soft-deleted
- **THEN** its board read returns `404`
- **AND** its stages and items remain stored

### Requirement: One schema for board state

The database schema SHALL create the board tables and attempt-link columns as
part of the same schema used for projects, attempts, sessions, and
conversations. There SHALL NOT be a second database or a separate schema for
board state, and no migration step SHALL be required for a fresh database.

#### Scenario: Fresh database has board tables

- **WHEN** the server opens a fresh database
- **THEN** the board tables and attempt-link columns exist
- **AND** a project can be created with its default stages without a migration

#### Scenario: Existing factory rows are unchanged

- **WHEN** the board schema is created alongside existing project and attempt
  rows
- **THEN** those rows keep their values
- **AND** attempts without a work-item link keep null link fields
