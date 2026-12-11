# Spec Delta

## ADDED Requirements

### Requirement: Prepare managed services before deployment
Before staging an app candidate, the factory SHALL provision all declared services, resolve declared secrets, and construct the runtime environment and network policy. A failure in any preparation step SHALL fail the attempt before staging or activation.

#### Scenario: Prepare a candidate with declared dependencies
- **WHEN** an attempt reaches deployment with valid service declarations and secrets
- **THEN** the factory prepares their runtime bindings before staging the candidate

#### Scenario: Preserve the active deployment on preparation failure
- **WHEN** provisioning, secret resolution, or network policy setup fails
- **THEN** the attempt fails before activation
- **AND** the current production deployment remains active

### Requirement: Keep service values out of attempt records
Attempt state, logs, result payloads, and telemetry SHALL NOT contain service passwords, secret values, S3 keys, or complete credential-bearing connection strings.

#### Scenario: Record a deployment failure safely
- **WHEN** a provider returns an error containing credential material
- **THEN** the attempt records a sanitized error
- **AND** logs and telemetry contain no credential values
