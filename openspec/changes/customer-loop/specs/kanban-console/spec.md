# Spec Delta

## ADDED Requirements

### Requirement: Show customer question sheets in project context

The project console SHALL let org members manage customer contacts, create and revoke question sheets, and view each sheet's language, expiry, decision list, and answer state. The console SHALL show the raw signed link only when a member creates it.

#### Scenario: Create and copy a customer sheet link
- **WHEN** a member creates a sheet from eligible decisions
- **THEN** the console shows the link once with its expiry and captured question count

#### Scenario: Reopen sheet metadata
- **WHEN** a member opens a previously created sheet
- **THEN** the console shows its status and answers without revealing the raw link

### Requirement: Show customer data gaps and external attribution

The project board and decision detail SHALL show `data-gap` decisions with their missing field and intake evidence. Decision history SHALL label customer answers as external sheet answers and show their contact label and sheet id.

#### Scenario: Review an intake gap
- **WHEN** a member opens a data-gap decision
- **THEN** the detail shows the missing required field and the intake submission that found it

#### Scenario: Review a customer answer
- **WHEN** a member opens history for an answered customer decision
- **THEN** the answer is attributed to the external contact and sheet without showing a verified identity claim
