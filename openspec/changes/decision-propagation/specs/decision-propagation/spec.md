# Spec Delta

## Purpose

Applies member decisions to durable project work and checks specifications against available implementation signals, so answers lead to recorded changes and conflicts enter the same inbox.

## ADDED Requirements

### Requirement: Propagate eligible answers exactly once

The system SHALL classify an eligible answer into a declared propagation action and record every produced reference on its answer event. Retrying propagation SHALL return the recorded result without repeating writes.

#### Scenario: Retry an already propagated answer

- **WHEN** propagation runs again for an answer with a recorded result
- **THEN** it returns the same produced references
- **AND** it creates no additional work items or discovery operations

#### Scenario: Direction answer belongs to workflow gates

- **WHEN** a `direction` decision is answered
- **THEN** propagation leaves attempt resumption and gate verdict handling to `workflow-gates`
- **AND** the answer event records that no propagation action ran

### Requirement: Classify answer outcomes deterministically

The system SHALL map eligible explicit answer actions to spec-change or code-fix work items. Explicit `none` SHALL record no action for every decision kind. A missing action SHALL record clarification and create internal clarification work without inferring facts from free text.

#### Scenario: Answer requests a spec correction

- **WHEN** a member answers a `spec-mismatch` or `wording-drift` decision with the spec-change action
- **THEN** propagation creates one linked work item that requests a spec delta

#### Scenario: Answer requests a code correction

- **WHEN** a member answers an eligible decision with the code-fix action
- **THEN** propagation creates one code-fix work item linked to the decision

#### Scenario: Member omits an action

- **WHEN** a member omits the action, including for a `default-applied` decision
- **THEN** propagation creates a clarification work item containing the decision and answer references
- **AND** the system does not apply the free text as a discovery write

#### Scenario: Member explicitly chooses no action

- **WHEN** a member answers any decision kind with the `none` action
- **THEN** the answer records a no-action outcome
- **AND** propagation creates no work item

#### Scenario: Member submits an internal clarification action

- **WHEN** a member submits `clarification` as the answer action
- **THEN** the system rejects the request as invalid
- **AND** it does not write an answer event

#### Scenario: Group 2 member submits an unsupported discovery batch

- **WHEN** a member submits `discovery_batch` in group 2
- **THEN** the system rejects the request as invalid
- **AND** it does not write an answer event

#### Scenario: Group 3 answer supplies a product fact

- **WHEN** a member answers an eligible decision with typed persona, story, or job operations after group 3 is implemented
- **THEN** propagation applies those operations as one discovery batch
- **AND** the result records the affected discovery record identifiers

### Requirement: Supersede propagation without rewriting history

A decision answer SHALL be immutable after it has produced work. A later correction SHALL answer a new linked decision, and its propagation SHALL create new work that references and supersedes the earlier produced references.

#### Scenario: Correct a settled answer

- **WHEN** a member answers a new decision linked to an already propagated decision
- **THEN** the new answer records its own produced references and supersedes the earlier references
- **AND** the earlier answer event and output remain readable

### Requirement: Reconcile specification and implementation signals

The system SHALL compare available specification and implementation signals and file a `spec-conflict` decision for each deterministic conflict it can identify. Reconciliation SHALL use the existing project, kind, and subject dedupe key so repeated checks append evidence to an open decision.

#### Scenario: Deterministic check finds a conflict

- **WHEN** reconciliation observes a configured deterministic signal pair that disagrees
- **THEN** it files an evidence-bearing `spec-conflict` decision through the existing decision store

#### Scenario: Reconciliation repeats an open conflict

- **WHEN** reconciliation finds the same conflict in a later run
- **THEN** it appends evidence to the existing open decision
- **AND** it does not create a second open decision for the same subject

#### Scenario: A fixed required file does not create a conflict

- **WHEN** a later attempt includes a file required by the specification
- **THEN** reconciliation files no conflict for that requirement
- **AND** it leaves any earlier open conflict unchanged

#### Scenario: A member accepts a spec conflict

- **WHEN** a member answers a `spec-conflict` with `none`
- **AND** a later attempt still lacks the required file
- **THEN** reconciliation files no new decision for that subject in the project

#### Scenario: A member requests a spec change

- **WHEN** a member answers a `spec-conflict` with `spec_change`
- **AND** a later attempt still lacks the required file
- **THEN** reconciliation files a new linked decision for that subject

#### Scenario: Reconciliation does not close an open conflict

- **WHEN** a later attempt includes a file from an existing open conflict
- **THEN** reconciliation does not file another conflict
- **AND** it leaves the existing decision open

#### Scenario: Semantic comparison needs an agent

- **WHEN** reconciliation cannot determine whether two signals conflict with deterministic rules
- **THEN** it requests a structured assessment through the agent port
- **AND** without an agent result it records no conflict decision

### Requirement: Reconciliation runs without infrastructure not yet available

The default reconciliation path SHALL use deterministic signals and SHALL run without a sandbox, worker fleet, or model credentials. Agent-based semantic assessment SHALL remain optional.

#### Scenario: Run the deterministic reconciliation path

- **WHEN** reconciliation runs with the default adapters and no model configured
- **THEN** it checks supported deterministic signals and returns its findings
