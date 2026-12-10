# Spec Delta

## ADDED Requirements

### Requirement: Read customer sheet and intake status through MCP

The authenticated MCP registry SHALL expose read-only operations for customer sheets and intake status. Reads SHALL use the transport actor's org membership and SHALL return `404` for a foreign project or sheet. Responses SHALL omit signed link credentials and uploaded file contents.

#### Scenario: Read a project customer sheet
- **WHEN** an org member reads a sheet through MCP
- **THEN** the result includes captured questions, language, expiry, and answer state without a link token

#### Scenario: Read intake status
- **WHEN** an org member reads project intake status through MCP
- **THEN** the result includes header, row count, digest, and data-gap decision ids without uploaded data

#### Scenario: Hide a foreign project
- **WHEN** an MCP actor reads a sheet or intake result from another org
- **THEN** the operation returns not found and includes no customer data

### Requirement: Keep customer writes outside MCP

The MCP registry SHALL NOT expose customer answer, link issuance, link revocation, or CSV upload operations.

#### Scenario: Customer answer tools are absent
- **WHEN** the server lists its MCP tools
- **THEN** no customer answer, link-management, or upload operation appears
