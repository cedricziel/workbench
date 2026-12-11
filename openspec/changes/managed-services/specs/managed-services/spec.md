# Spec Delta

## Purpose

Defines how app declarations create managed database and object-storage resources, how deployments receive those bindings, and how the factory controls their network access and lifetime.

## ADDED Requirements

### Requirement: Apps declare supported managed services
The versioned app spec SHALL declare each Postgres database and S3-compatible object-storage binding by a unique name. The factory SHALL reject unsupported service kinds, duplicate names, and malformed declarations before provisioning.

#### Scenario: Validate declared services
- **WHEN** an app spec declares named Postgres and object-storage services
- **THEN** validation returns typed declarations for both services

#### Scenario: Reject invalid declarations before side effects
- **WHEN** an app spec contains an unsupported service kind or duplicate name
- **THEN** validation fails before any service is provisioned

### Requirement: Provision resources within project and environment scope
The factory SHALL provision each declared service for its owning project and environment. A production binding SHALL be stable across deployments. A repeated provisioning request for the same binding SHALL return the existing resource rather than create another one.

#### Scenario: Reuse production resources on redeploy
- **WHEN** a project deploys a later app version with the same service declaration
- **THEN** the factory reuses the production database or bucket
- **AND** the service data remains available

#### Scenario: Isolate preview resources
- **WHEN** two attempts for one project declare the same service
- **THEN** each preview receives a distinct database and bucket
- **AND** neither preview can access production service resources

### Requirement: Provide service bindings only to the deployed app
Before a container deploys, the factory SHALL provision declared services and make their connection values available only as runtime environment variables for that app and environment. Provisioning or binding failure SHALL fail deployment before activation.

#### Scenario: Inject declared service values at runtime
- **WHEN** a candidate has valid Postgres and object-storage bindings
- **THEN** the container receives the documented connection environment variables
- **AND** the previous production deployment remains active until activation succeeds

#### Scenario: Stop deployment when provisioning fails
- **WHEN** a declared service cannot be provisioned
- **THEN** the attempt fails before candidate activation
- **AND** the current production deployment remains active

### Requirement: Restrict runtime egress to declared services
Runtime app egress SHALL be denied by default. The runtime SHALL permit only the network destinations and ports required by that deployment's declared service bindings.

#### Scenario: Permit declared service access
- **WHEN** a deployed app connects to its declared Postgres or object-storage endpoint
- **THEN** the runtime network policy permits that connection

#### Scenario: Deny undeclared egress
- **WHEN** a deployed app connects to an undeclared destination
- **THEN** the runtime network policy blocks the connection

### Requirement: Expire preview service resources
Preview service resources SHALL be isolated per attempt and SHALL be deleted when the preview expires or is discarded. The default preview lifetime SHALL be 24 hours, matching the container preview lifetime.

#### Scenario: Delete services with an expired preview
- **WHEN** a preview reaches its expiry time
- **THEN** its database, bucket, credentials, and network allowances are removed
- **AND** production resources remain unchanged

### Requirement: Deprovision resources after project deletion
Project deletion SHALL schedule production service resources for idempotent deprovision after a configurable 30-day retention period. Deprovisioning SHALL remove service credentials and network allowances.

#### Scenario: Retain resources during the deletion grace period
- **WHEN** a project is deleted
- **THEN** its production resources remain unavailable to deployments but are retained for 30 days by default
- **AND** the project is not served during that period

#### Scenario: Deprovision after retention
- **WHEN** the configured retention period ends
- **THEN** the factory deletes the project's production service resources
- **AND** a repeated cleanup does not recreate or fail on already deleted resources
