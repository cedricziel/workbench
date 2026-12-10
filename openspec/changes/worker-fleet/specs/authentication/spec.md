# Spec Delta

## ADDED Requirements

### Requirement: Worker tokens are separate from person tokens

The system SHALL authenticate worker API requests with per-worker bearer tokens, independently of OIDC sessions and person API tokens. Worker tokens SHALL be high entropy, returned once at issue time, stored only as SHA-256 hashes, and revocable by an operator.

#### Scenario: Worker token authenticates only the worker API

- **WHEN** a worker sends a valid worker token to a worker route
- **THEN** the request is authenticated as its worker identity
- **AND** the token does not authenticate a person-facing API or MCP request

#### Scenario: Person token cannot authenticate as a worker

- **WHEN** a person API token is sent to a worker route
- **THEN** the control plane returns `401`
- **AND** it does not lease work

#### Scenario: Worker token is never exposed after issue

- **WHEN** an operator lists or revokes worker credentials
- **THEN** responses contain token metadata but no raw token or token hash

### Requirement: Worker credential management requires operator identity

Worker token issuance, listing, and revocation SHALL require an authenticated operator identity resolved from the configured identity-provider group. The system SHALL deny these operations when no operator group is configured.

#### Scenario: Configured operator manages worker tokens

- **WHEN** a signed-in identity belongs to the configured operator group
- **THEN** it can issue, list, and revoke worker tokens

#### Scenario: Other signed-in identity cannot manage worker tokens

- **WHEN** a signed-in identity does not belong to the configured operator group
- **THEN** worker credential management returns `404`
- **AND** reveals no worker credential metadata
