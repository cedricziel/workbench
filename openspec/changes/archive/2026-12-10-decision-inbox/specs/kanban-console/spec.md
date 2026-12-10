# Spec Delta

## ADDED Requirements

### Requirement: Org decision inbox destination

The console SHALL add a `Decision Inbox` destination after `Chat` in the navigation rail. It SHALL show open decisions across the selected org's live projects, grouped by blocking level and kind, with changed-since-last-look markers.

#### Scenario: Open the inbox without a project

- **WHEN** a member selects Decision Inbox with no project selected
- **THEN** the org inbox is shown without asking the member to select a project

#### Scenario: Navigate to a decision's project

- **WHEN** a member opens a decision from the inbox
- **THEN** its detail shows the project context and offers navigation to its board item

#### Scenario: Show changed decisions

- **WHEN** a decision changes after the member's prior inbox read
- **THEN** the inbox marks it changed
- **AND** the next unchanged read clears that marker

### Requirement: Decision details and answers in the console

A decision detail view SHALL show its question, evidence, options, default applied, audience, affected work, source attempts, answer state, and answer history. Members SHALL be able to answer eligible member-audience decisions and perform only the homogeneous bulk actions defined by the decision inbox capability.

#### Scenario: Read decision details

- **WHEN** a member opens a decision detail
- **THEN** the console shows the decision fields and append-only answer history
