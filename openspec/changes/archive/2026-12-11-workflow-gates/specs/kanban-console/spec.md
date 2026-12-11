# Spec Delta

## ADDED Requirements

### Requirement: Console identifies gate decisions

The console SHALL identify gate decisions in the org inbox and project board with the gate name, affected attempt, current attempt state, and available verdicts. Authorized people SHALL answer through the existing decision controls.

#### Scenario: Show a waiting attempt on its project board
- **WHEN** a project has an attempt awaiting a gate
- **THEN** the attempt shows the gate name and linked open decision
- **AND** the attempt is not shown as deployed or failed

#### Scenario: Answer a member gate in the console
- **WHEN** an org member opens a member-audience gate decision
- **THEN** the decision controls offer `proceed` and `stop`
- **AND** the console submits the existing decision answer operation

#### Scenario: Hide operator answer controls from members
- **WHEN** an ordinary org member opens an operator-review decision
- **THEN** the console identifies the operator audience
- **AND** it does not offer answer controls

### Requirement: Console exposes org policy and project overrides

The console SHALL provide org workflow policy controls for org owners and admins and project override controls for org members. Each view SHALL show the effective value and whether an org lock prevents a project change. All four gates SHALL default to off.

#### Scenario: Org admin edits a gate policy
- **WHEN** an org owner or admin opens workflow settings
- **THEN** they can enable, disable, and lock each gate

#### Scenario: Member edits project override
- **WHEN** an org member opens project gate settings for an unlocked gate
- **THEN** they can set the project override to enabled, disabled, or inherit
- **AND** the view shows the effective value

#### Scenario: Locked gate cannot be overridden
- **WHEN** an org member opens project settings for a locked gate
- **THEN** the override control is disabled
- **AND** the view explains the effective org value
