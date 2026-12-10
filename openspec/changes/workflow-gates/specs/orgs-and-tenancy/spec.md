# Spec Delta

## ADDED Requirements

### Requirement: Org workflow policy is org-scoped

The system SHALL provide org-scoped workflow policy reads and updates for all four gates. Only an org owner or admin SHALL update org policy. A caller outside the org SHALL receive `404` without policy data.

#### Scenario: Org admin updates policy
- **WHEN** an org admin enables and locks the spec gate
- **THEN** the org policy reports the enabled and locked values

#### Scenario: Org member cannot update policy
- **WHEN** an ordinary member tries to update org workflow policy
- **THEN** the request returns `403`
- **AND** the policy remains unchanged

#### Scenario: Foreign org policy is hidden
- **WHEN** a caller outside the org reads or updates its workflow policy
- **THEN** the request returns `404`
- **AND** no policy values are returned

### Requirement: Project gate overrides follow org policy locks

An org member SHALL read and update gate overrides for a project in that org. A locked org gate SHALL reject a project override update with `409` and SHALL retain the existing override. Project reads SHALL include the stored override, org lock, and effective value for every gate.

#### Scenario: Member updates a project override
- **WHEN** an org member enables the preview gate for a project and the org has not locked it
- **THEN** the project override is stored and the effective setting is enabled

#### Scenario: Locked gate override is refused
- **WHEN** an org member changes an override for an org-locked gate
- **THEN** the request returns `409`
- **AND** the stored override remains unchanged

#### Scenario: Foreign project override is hidden
- **WHEN** a caller outside the owning org reads or updates a project's gate overrides
- **THEN** the request returns `404`
- **AND** no override values are returned
