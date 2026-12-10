# Spec Delta

## Purpose

Records agent and human decisions beside project work and gives org members one place to review changes and record answers.

## ADDED Requirements

### Requirement: Decision work items

A decision SHALL be a work item on its project board with a kind, question, evidence, options, optional default applied, blocking level, audience, affected records, and answer state. A decision SHALL support a later gate verdict through the same answer fields without implementing workflow gates in this change.

#### Scenario: File a decision

- **WHEN** an agent result contains a valid decision for a project
- **THEN** the board contains a decision work item with its structured fields and source attempt

#### Scenario: Gate decision uses the shared record

- **WHEN** a later workflow gate creates a blocking decision
- **THEN** its verdict is stored as the decision answer without a separate approval record

### Requirement: Structured agent decision results

Agent results SHALL contain schema-validated `decisions` and `spec_mismatches` arrays, including empty arrays when there are no entries. The factory SHALL file valid entries and reject malformed result payloads without scraping prose or accepting answer fields from the agent.

#### Scenario: File structured output

- **WHEN** an agent returns valid entries in either array
- **THEN** the factory files them and links each record to its attempt

#### Scenario: Reject malformed output

- **WHEN** an agent result has an invalid decision or mismatch shape
- **THEN** the result is rejected with a recorded validation error and no partial entries are filed

### Requirement: Decision deduplication

Filing SHALL deduplicate open decisions by project and subject. A scenario identifier SHALL be the subject when present; otherwise a discovery-record identifier SHALL be used when present; otherwise the normalized question and kind SHALL form the subject. Duplicate filing SHALL append evidence to the open decision. Answered records SHALL NOT be reopened; a later recurrence SHALL create a new record linked to the prior decision.

#### Scenario: Same scenario is filed twice

- **WHEN** two attempts file a decision for the same project and scenario
- **THEN** one open decision remains and contains evidence from both attempts

#### Scenario: Different projects ask the same question

- **WHEN** two projects file identical questions
- **THEN** each project has its own decision

#### Scenario: Settled decision is raised again

- **WHEN** an agent files a subject with a prior answered decision
- **THEN** a new open decision is created and retains a link to the earlier answer

### Requirement: Org decision inbox

The system SHALL provide an inbox for decisions across an org's live projects, grouped by blocking level and kind. Blocking levels SHALL be ordered `blocks-work`, `blocks-release`, then `informational`. Access SHALL use the authenticated actor's membership, and a non-member SHALL receive `404`. Any org member SHALL be able to read the inbox and answer a `member`-audience decision.

#### Scenario: Read inbox

- **WHEN** a member reads an org inbox
- **THEN** it lists open decisions across that org's live projects in the defined grouping order

#### Scenario: Hide another org's inbox

- **WHEN** a caller requests an inbox for an org they do not belong to
- **THEN** the response is `404` with no decision data

### Requirement: Changed-since-last-look digest

The inbox SHALL identify decisions created, updated, or answered since the member's last inbox read. Reading the inbox SHALL advance only that member's last-seen marker. The digest SHALL be computed on demand and SHALL NOT send scheduled notifications.

#### Scenario: Show new changes once

- **WHEN** a member reads after a decision changes and reads again with no intervening change
- **THEN** the first read marks the decision changed and the second does not

#### Scenario: Keep member cursors independent

- **WHEN** one member reads the inbox
- **THEN** another member's last-seen marker is unchanged

### Requirement: Member answers

An authenticated org member SHALL answer an open `member`-audience decision through HTTP. The answer SHALL record the actor, time, selected option or free text, and resulting work references in an append-only org decision log. `end-customer` and `operator` audience decisions SHALL remain unanswerable through these member operations. Agents SHALL NOT answer decisions.

#### Scenario: Answer a decision

- **WHEN** a member submits an allowed answer to an open decision
- **THEN** the decision is answered and the log records the actor and answer

#### Scenario: Reject an agent answer

- **WHEN** an agent result attempts to answer a decision
- **THEN** the answer is rejected as invalid output and the decision remains open

#### Scenario: Reject an answer from another org

- **WHEN** a member answers a decision in an org they do not belong to
- **THEN** the operation returns `404` and leaves the decision unchanged

### Requirement: Bulk answers

The inbox SHALL support atomic bulk approval only for homogeneous `wording-drift` decisions and atomic acknowledgment only for homogeneous `default-applied` decisions. The response SHALL report the outcome for each requested decision. A mixed-kind, inaccessible, invalid, or oversized request SHALL fail without answering any item.

#### Scenario: Bulk acknowledge defaults

- **WHEN** a member acknowledges several open `default-applied` decisions
- **THEN** all are answered together and each outcome is returned

#### Scenario: Mixed bulk request fails atomically

- **WHEN** a bulk request includes an unsupported kind or inaccessible decision
- **THEN** no decision is answered and the response identifies the invalid entry
