# workflow-gates Specification

## Purpose

Lets organizations pause attempts at named workflow gates and answer each pause through the existing decision inbox.

## Requirements

### Requirement: Workflow gates have org policy and project overrides

The system SHALL support `spec`, `preview`, `promote`, and `operator-review` gates. Each gate SHALL default to disabled. An org policy SHALL store an enabled value and a lock value for each gate. A project SHALL store an optional enabled override for each gate. When a gate is locked, the org enabled value SHALL be effective and the project override SHALL be ignored. Otherwise, a project override SHALL take precedence over the org value.

#### Scenario: New organization starts with gates disabled
- **WHEN** an organization is created
- **THEN** all four gates are disabled and unlocked

#### Scenario: Project inherits org gate policy
- **WHEN** a project has no override for an unlocked gate
- **THEN** the effective setting equals the org setting

#### Scenario: Project override enables an unlocked gate
- **WHEN** an org has an unlocked disabled gate and a member enables that gate for a project
- **THEN** the effective setting is enabled for that project
- **AND** other projects keep their own effective settings

#### Scenario: Locked org gate ignores project override
- **WHEN** an org locks a gate enabled and a project stores a disabled override
- **THEN** the effective gate remains enabled

### Requirement: A gate pauses an attempt as a decision

When an enabled gate is reached, the system SHALL pause the attempt in its gate-specific `awaiting_*` state and create one open `direction` decision with blocking level `blocks-work` or `blocks-release`, the matching audience, and `proceed` and `stop` options. The decision SHALL identify the attempt and gate. The attempt SHALL retain the checkpoint needed to continue without rerunning completed stages.

#### Scenario: Spec gate pauses before generation
- **WHEN** an attempt reaches the end of `specifying` and the spec gate is enabled
- **THEN** the attempt enters `awaiting_spec`
- **AND** a blocking member-audience direction decision is added to the org inbox
- **AND** the agent has not started generation

#### Scenario: Release gates pause a staged candidate
- **WHEN** an attempt has staged its candidate and an enabled preview, operator-review, or promote gate is reached
- **THEN** the attempt enters the matching `awaiting_preview`, `awaiting_operator_review`, or `awaiting_promote` state
- **AND** the decision identifies the staged attempt and the requested review

#### Scenario: Disabled gates do not pause attempts
- **WHEN** an attempt reaches a disabled gate
- **THEN** it continues to the next pipeline stage without creating a gate decision

### Requirement: Gate answers resume or stop the attempt

An authorized `proceed` answer SHALL close the gate decision and resume the attempt from its saved checkpoint. An authorized `stop` answer SHALL close the decision and end the attempt as `failed` with a gate-stop reason. Gate verdicts SHALL use the existing decision answer and answer-event fields.

#### Scenario: Proceed resumes after the gate
- **WHEN** an authorized member answers `proceed` on an open gate decision
- **THEN** the decision records the actor and answer
- **AND** the attempt leaves its `awaiting_*` state and resumes after that gate

#### Scenario: Stop ends the attempt
- **WHEN** an authorized reviewer answers `stop` on an open gate decision
- **THEN** the decision records the actor and answer
- **AND** the attempt becomes `failed` with a gate-stop reason
- **AND** no later pipeline stage runs

#### Scenario: Gate answer is single-use
- **WHEN** a caller answers a gate decision that is already answered
- **THEN** the request fails with a conflict
- **AND** the attempt does not change

### Requirement: Preview gate uses the existing staged candidate

The preview gate SHALL pause after the current `Deployer::stage` operation and before `Deployer::activate`. The decision SHALL describe the staged candidate and attempt, but SHALL NOT claim that a separate preview URL or isolated runtime exists.

#### Scenario: Review a staged candidate
- **WHEN** the preview gate is enabled and staging succeeds
- **THEN** the attempt waits in `awaiting_preview` before activation
- **AND** the decision identifies the staged deployment metadata
- **AND** the current live deployment remains active until the attempt continues

#### Scenario: Preview service is not available
- **WHEN** a reviewer opens a preview gate decision
- **THEN** the inbox does not present a preview URL unless an adapter actually provides one

### Requirement: Gate decisions use the existing inbox

The system SHALL show open gate decisions in the existing org decision inbox, identify their gate and attempt, and allow authorized reviewers to answer them through the existing decision answer path. The system SHALL NOT add a separate approval record or answer endpoint for gates.

#### Scenario: Inbox groups a gate decision
- **WHEN** a member reads the org decision inbox while a gate is open
- **THEN** the gate decision appears in its blocking-level and kind group
- **AND** its project, attempt, gate, and answer options are available

#### Scenario: Gate has one answer record
- **WHEN** a gate receives a verdict
- **THEN** the decision's current answer and append-only answer event contain that verdict
- **AND** no second gate approval record is created
