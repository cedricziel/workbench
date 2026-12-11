# Spec Delta

## Purpose

Routes coding-agent model requests through a factory-owned gateway that enforces attempt budgets and records attributable usage without exposing provider credentials.

## ADDED Requirements

### Requirement: Coding-agent model traffic uses the gateway
When sandboxed generation is enabled, all coding-agent model requests SHALL pass through the factory-owned gateway. The gateway SHALL forward to exactly one configured provider and model, and SHALL reject requests for an unconfigured upstream.

#### Scenario: Configured upstream receives a request
- **WHEN** an authorized attempt sends a model request
- **THEN** the gateway forwards it to the configured provider and model
- **AND** the sandbox does not connect to that provider directly

#### Scenario: Upstream configuration is absent
- **WHEN** sandboxed generation is enabled without both an upstream provider and model
- **THEN** startup fails with a configuration error

### Requirement: Gateway credentials are scoped to one attempt
The gateway SHALL authenticate a short-lived credential scoped to one attempt, project, and organization. It SHALL reject expired, revoked, or mismatched credentials before forwarding a request.

#### Scenario: Credential names another project
- **WHEN** a gateway credential is used with a different project or organization scope
- **THEN** the gateway rejects the request without contacting the provider

#### Scenario: Credential is expired
- **WHEN** an expired attempt credential is presented
- **THEN** the gateway rejects the request without contacting the provider

### Requirement: Model usage is recorded by org, project, and attempt
For each completed upstream response, the gateway SHALL record provider-reported input and output token counts with the organization, project, attempt, configured provider and model, and event time. The ledger SHALL support org and project usage totals for the current UTC calendar month. Failed or incomplete responses SHALL NOT be recorded as completed token usage.

#### Scenario: Successful response records usage
- **WHEN** the provider returns a completed response with usage counts
- **THEN** the ledger records those counts once against the credential's org, project, and attempt

#### Scenario: Usage is attributed to its project
- **WHEN** a member reads usage for a project and its org
- **THEN** project totals include only that project's records
- **AND** org totals include records for its projects

### Requirement: Dispatched failures record conservative estimated usage
When a request is dispatched but no complete provider usage record is available, the gateway SHALL record the full request reservation as estimated input usage before releasing it. A failure classified before dispatch SHALL release the reservation without recording usage.

#### Scenario: Dispatched request fails before usage is available
- **WHEN** a dispatched request times out, returns an unsuccessful or malformed response, omits usage, or its accounting task fails
- **THEN** the gateway records the reserved token amount as estimated input usage under the request id
- **AND** releases the reservation

#### Scenario: Connection fails before dispatch
- **WHEN** the upstream connection fails before the request is dispatched
- **THEN** the gateway releases the reservation without recording estimated usage

### Requirement: Gateway enforces configured token budgets
The gateway SHALL enforce configured per-attempt, per-project, and per-org token budgets. It SHALL reserve the requested maximum before forwarding and reconcile the reservation against reported usage after the response. A request that cannot be reserved SHALL be rejected without contacting the provider.

#### Scenario: Request exceeds an attempt budget
- **WHEN** a request would exceed the attempt's remaining token budget
- **THEN** the gateway rejects it before forwarding

#### Scenario: Concurrent requests compete for a budget
- **WHEN** concurrent requests would together exceed a project or org budget
- **THEN** reservations allow only requests that fit within the remaining budget

#### Scenario: Provider reports lower usage than reserved
- **WHEN** a successful response uses fewer tokens than reserved
- **THEN** the gateway releases the unused reservation
- **AND** stores the reported usage

### Requirement: Gateway protects provider credentials and request data
Only the gateway SHALL hold upstream provider credentials. Gateway errors and logs SHALL NOT expose provider credentials, attempt credentials, prompts, or generated source.

#### Scenario: Upstream returns an error containing a credential
- **WHEN** the gateway receives an upstream error that contains sensitive credentials
- **THEN** the client receives a sanitized error
- **AND** telemetry contains no credential, prompt, or source text
