# Spec Delta

## ADDED Requirements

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
