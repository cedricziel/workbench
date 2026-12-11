# Spec Delta

## Purpose

Defines storage and delivery of org and project secrets while keeping secret values unavailable to API reads, MCP clients, agents, build sandboxes, logs, and telemetry.

## ADDED Requirements

### Requirement: Encrypt secrets at rest
The factory SHALL encrypt every stored org or project secret with authenticated encryption using a 32-byte key supplied through configuration. Startup SHALL reject a missing or invalid key when secret storage is enabled.

#### Scenario: Store an encrypted secret
- **WHEN** an authorized member writes a secret
- **THEN** persistent storage contains ciphertext and required encryption metadata
- **AND** it does not contain the plaintext value

#### Scenario: Refuse unsafe secret configuration
- **WHEN** secret storage is enabled without a valid encryption key
- **THEN** the factory fails startup with a configuration error
- **AND** it does not log the supplied key

### Requirement: Scope secret names to an org or project
Each secret SHALL belong to exactly one org or project. An app SHALL name each secret and its scope in its app spec. The factory SHALL resolve only secrets from the app's org or project and SHALL NOT apply implicit scope precedence.

#### Scenario: Resolve an explicitly scoped secret
- **WHEN** an app declares an existing org-scoped or project-scoped secret
- **THEN** the factory resolves that secret from the declared scope

#### Scenario: Reject cross-org secret references
- **WHEN** an app requests a secret owned by another org
- **THEN** resolution fails without returning the secret value

### Requirement: Provide write-only HTTP secret operations
Authenticated members SHALL be able to create, replace, list metadata for, and delete secrets through HTTP. HTTP responses SHALL never include secret values. MCP SHALL expose no secret read, write, list, or delete operation.

#### Scenario: Write and list a secret
- **WHEN** an org member writes a secret and later lists secrets in that scope
- **THEN** the write response and list contain the name and metadata only
- **AND** neither response contains the value

#### Scenario: Hide secret operations from MCP
- **WHEN** an MCP client lists available tools
- **THEN** no secret operation is present

### Requirement: Deliver secrets only to the matching runtime
The factory SHALL resolve app-declared secrets only for deployment and SHALL pass them only to the matching app runtime. It SHALL NOT pass secret values to agent or build sandboxes, generated source, attempt logs, traces, metrics, or error messages.

#### Scenario: Resolve a secret during deployment
- **WHEN** a candidate declares an existing scoped secret
- **THEN** only that candidate receives the value in its runtime environment
- **AND** the factory does not include the value in logs or telemetry

#### Scenario: Fail closed for a missing secret
- **WHEN** a candidate declares a secret that is missing or cannot be decrypted
- **THEN** deployment fails before activation
- **AND** the current production deployment remains active

### Requirement: Enforce secret scope authorization
Every secret HTTP operation SHALL verify membership in the owning org. A caller outside that org SHALL receive `404` without secret metadata or value. A project-scoped secret operation SHALL also verify that the project belongs to the requested org.

#### Scenario: Reject access from another org
- **WHEN** a member requests secret metadata for an org they do not belong to
- **THEN** the response is `404`
- **AND** no secret data is returned
