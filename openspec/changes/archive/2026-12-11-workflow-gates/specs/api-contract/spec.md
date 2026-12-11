# Spec Delta

## ADDED Requirements

### Requirement: Workflow gate policy routes

The HTTP API SHALL expose `GET` and `PATCH /api/orgs/:org_id/workflow-policy` for org policy and `GET` and `PATCH /api/projects/:id/workflow-gates` for project overrides and effective values. Responses SHALL identify the four gates and include enabled, locked, override, and effective values where they apply. Unknown or inaccessible orgs and projects SHALL return `404`.

#### Scenario: Read org workflow policy
- **WHEN** an org member requests its workflow policy
- **THEN** the response lists `spec`, `preview`, `promote`, and `operator-review` settings

#### Scenario: Read effective project gates
- **WHEN** an org member reads a project's gate settings
- **THEN** the response includes its overrides and effective values after org locks

#### Scenario: Update project gate override
- **WHEN** an org member patches a project gate override
- **THEN** the response returns the updated override and effective value

### Requirement: Gate decision uses the existing answer contract

The API SHALL use the existing decision answer route for gate verdicts. Gate answers SHALL accept only the values `proceed` or `stop`, and the response SHALL include the updated decision and attempt state. The API SHALL NOT expose a separate gate approval route.

#### Scenario: Answer a gate
- **WHEN** an authorized reviewer posts `proceed` or `stop` to the existing decision answer route
- **THEN** the response includes the recorded decision answer and updated attempt

#### Scenario: Reject an invalid gate verdict
- **WHEN** a caller posts any other answer to a gate decision
- **THEN** the API returns a validation error and leaves the gate open
