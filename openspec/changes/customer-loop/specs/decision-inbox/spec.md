# Spec Delta

## MODIFIED Requirements

### Requirement: Member answers

An authenticated org member SHALL answer an open `member`-audience decision through HTTP. The answer SHALL record the actor, time, selected option or free text, and resulting work references in an append-only org decision log. `customer` and `operator` audience decisions SHALL remain unanswerable through these member operations. Agents SHALL NOT answer decisions.

#### Scenario: Answer a decision
- **WHEN** a member submits an allowed answer to an open `member`-audience decision
- **THEN** the decision is answered and the log records the actor and answer

#### Scenario: Reject an agent answer
- **WHEN** an agent result attempts to answer a decision
- **THEN** the answer is rejected as invalid output and the decision remains open

#### Scenario: Reject an answer from another org
- **WHEN** a member answers a decision in an org they do not belong to
- **THEN** the operation returns `404` and leaves the decision unchanged

#### Scenario: Keep customer answers out of member operations
- **WHEN** a member submits a customer-audience decision through the member answer route
- **THEN** the operation rejects the answer and leaves the decision open

## ADDED Requirements

### Requirement: Customer question and data-gap decisions

The system SHALL support `customer-question` and `data-gap` decision kinds. Customer sheets SHALL select only open decisions whose audience is `customer`; member answers SHALL use the separate `member` audience.

#### Scenario: File a customer question
- **WHEN** the factory files a valid customer question
- **THEN** the project board contains a `customer-question` decision with audience `customer`

#### Scenario: File an intake gap
- **WHEN** deterministic intake finds a missing required field
- **THEN** the project board contains a deduplicated `data-gap` decision with audience `customer`

### Requirement: Customer answers retain external attribution

An answer submitted through a valid customer sheet SHALL use the same decision answer record and append-only event as other answers. Its actor SHALL identify the external contact and sheet, and SHALL NOT be represented as an org member or verified identity.

#### Scenario: Read a customer answer in history
- **WHEN** an org member reads history for a customer decision answered through a sheet
- **THEN** the history includes the answer, time, and external contact and sheet attribution

#### Scenario: Preserve the first answer
- **WHEN** an answered customer decision receives another submission
- **THEN** the second submission is rejected and the original answer event remains unchanged
