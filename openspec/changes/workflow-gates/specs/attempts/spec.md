# Spec Delta

## ADDED Requirements

### Requirement: Attempts can wait at workflow gates

Attempts SHALL support `awaiting_spec`, `awaiting_preview`, `awaiting_promote`, and `awaiting_operator_review` states. These states SHALL be non-terminal and SHALL expose the current gate decision with the attempt. A waiting attempt SHALL not run another pipeline stage until its gate is answered.

#### Scenario: Read a waiting attempt
- **WHEN** a client reads an attempt paused at a gate
- **THEN** the attempt reports its `awaiting_*` state and linked gate decision
- **AND** it has no terminal error

#### Scenario: Waiting attempt does not advance
- **WHEN** an attempt is awaiting a gate and no verdict has been recorded
- **THEN** no later pipeline stage runs

### Requirement: Gate continuation resumes at the saved checkpoint

When a gate is answered with `proceed`, the attempt SHALL resume after the completed checkpoint. Resuming SHALL NOT rerun a completed spec-writing, generation, build, or staging stage. A gate answer of `stop` SHALL transition the attempt to `failed`, preserve its gate decision and answer history, and record a gate-stop reason.

#### Scenario: Resume after spec approval
- **WHEN** a spec-gated attempt is answered `proceed`
- **THEN** it continues with generation using the already written `SPEC.md`
- **AND** it does not call the spec writer again

#### Scenario: Resume after a staged-candidate gate
- **WHEN** a preview, operator-review, or promote gate is answered `proceed`
- **THEN** the attempt continues from the saved staged deployment
- **AND** it does not regenerate, rebuild, or stage the same candidate again

#### Scenario: Stop at a gate
- **WHEN** a gate answer is `stop`
- **THEN** the attempt becomes `failed`
- **AND** its error and logs identify the gate that stopped it
