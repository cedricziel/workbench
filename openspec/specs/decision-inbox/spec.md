# decision-inbox Specification

## Purpose

Records agent and human decisions beside project work and gives org members one place to review changes and record answers.

## Requirements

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

The inbox SHALL identify open decisions whose `updated_at` differs from the version last seen by the member, or that have no seen version. It SHALL list answered decisions changed since that member saw an earlier version, with the answerer and answer time. The digest SHALL be computed on demand and SHALL NOT send scheduled notifications.

#### Scenario: Show new changes once

- **WHEN** a member reads after a decision changes and reads again with no intervening change
- **THEN** the first read marks the decision changed and the second does not

#### Scenario: Report an answer once

- **WHEN** a member saw an open decision and another member answers it
- **THEN** the inbox lists the answer with its actor and time
- **AND** a later marked read does not list that answer again

#### Scenario: Read without changing seen versions

- **WHEN** an inbox read uses `mark_seen=false`
- **THEN** it reports the same changed state on the next read

### Requirement: Inbox reads control seen versions

A read with `mark_seen=true` SHALL record the returned decision versions for that member only. A read with `mark_seen=false` SHALL leave seen versions unchanged. HTTP inbox reads SHALL pass `true`; MCP inbox reads SHALL pass `false`.

#### Scenario: HTTP marks returned decisions seen

- **WHEN** a member reads the inbox over HTTP
- **THEN** the returned decision versions are marked seen for that member

#### Scenario: MCP leaves member seen versions unchanged

- **WHEN** an agent reads the inbox through MCP
- **THEN** the member's seen versions are unchanged

#### Scenario: Keep member seen versions independent

- **WHEN** one member reads the inbox
- **THEN** another member's seen versions are unchanged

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

### Requirement: Member answers enforce size and reference limits

An answer SHALL contain at most 4,000 bytes. A member MAY include at most 50 distinct resulting work-item ids from the decision's project, excluding the decision itself.

#### Scenario: Reject an oversized answer

- **WHEN** a member submits an answer over 4,000 bytes
- **THEN** the request fails without answering the decision

#### Scenario: Reject invalid resulting work references

- **WHEN** resulting ids are duplicated, belong to another project, exceed 50 ids, or include the decision itself
- **THEN** the request fails without answering the decision

### Requirement: Bulk answers

The inbox SHALL support atomic bulk approval only for homogeneous `wording-drift` decisions and atomic acknowledgment only for homogeneous `default-applied` decisions. The response SHALL report the outcome for each requested decision in request order. A mixed-kind, inaccessible, invalid, or oversized request SHALL fail without answering any item. Bulk failures SHALL return a structured list of every offending `{id, reason}` pair.

#### Scenario: Bulk acknowledge defaults

- **WHEN** a member acknowledges several open `default-applied` decisions
- **THEN** all are answered together and each outcome is returned

#### Scenario: Mixed bulk request fails atomically

- **WHEN** a bulk request includes an unsupported kind or inaccessible decision
- **THEN** no decision is answered and the response identifies the invalid entry

### Requirement: Gate decisions appear in the org inbox

Each gate decision SHALL be a `direction` decision linked to one attempt and one gate. It SHALL use `blocks-work` for the spec gate and `blocks-release` for preview, promote, and operator-review gates. The inbox SHALL identify the gate and attempt and retain the standard decision evidence and answer history.

#### Scenario: Read a gate decision
- **WHEN** an org member reads the inbox with an open gate decision
- **THEN** the inbox identifies its project, attempt, gate, blocking level, and allowed verdicts

#### Scenario: Gate verdict remains in decision history
- **WHEN** a gate decision is answered
- **THEN** the decision history includes the verdict, actor, and answer time
- **AND** the attempt references the same decision

### Requirement: Gate verdicts use decision answer operations

An authorized reviewer SHALL answer a gate through the existing single-decision answer operation with `proceed` or `stop`. Member-audience gates SHALL be answerable by any org member. Operator-audience gates SHALL be answerable by an org owner or admin. Agents and callers without the required membership role SHALL NOT answer a gate.

#### Scenario: Member answers a member-audience gate
- **WHEN** an org member answers an open spec, preview, or promote gate
- **THEN** the answer operation records the verdict and resumes or stops the attempt

#### Scenario: Org admin answers operator review
- **WHEN** an org owner or admin answers an open operator-review gate
- **THEN** the answer operation records the verdict and resumes or stops the attempt

#### Scenario: Member cannot answer operator review
- **WHEN** an ordinary org member answers an operator-review gate
- **THEN** the operation returns `403`
- **AND** the decision and attempt remain unchanged

#### Scenario: Gate answer rejects other values
- **WHEN** a caller answers a gate with a value other than `proceed` or `stop`
- **THEN** the operation returns a validation error
- **AND** the decision remains open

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
