# Spec Delta

## ADDED Requirements

### Requirement: Workflow gate state survives process restarts

The store SHALL persist org gate policy, project overrides, attempt gate checkpoints, and the link between each gate decision and its attempt. A decision answer and its resulting attempt transition SHALL commit atomically. No policy, answer, or checkpoint state SHALL depend only on process memory.

#### Scenario: Read policy after reconnect
- **WHEN** the store reconnects after org policy and project overrides were saved
- **THEN** it returns the same policy and effective settings

#### Scenario: Read a waiting gate after reconnect
- **WHEN** the store reconnects while an attempt is awaiting a gate
- **THEN** it returns the awaiting state, decision link, staged deployment when present, and resume checkpoint

#### Scenario: Answer and resume commit together
- **WHEN** an authorized reviewer proceeds at a gate
- **THEN** the decision answer and transition to `queued` are committed together
- **AND** neither change is visible without the other

#### Scenario: Failed answer transaction changes nothing
- **WHEN** a gate answer cannot update both decision and attempt
- **THEN** the transaction rolls back
- **AND** the decision stays open and the attempt stays awaiting
