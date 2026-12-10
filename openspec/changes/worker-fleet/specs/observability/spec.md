# Spec Delta

## ADDED Requirements

### Requirement: Worker telemetry identifies the execution host

Workers SHALL use the standard `OTEL_*` configuration, set the service name to `workbench-worker` by default, and include a non-secret worker identifier on worker spans. Worker telemetry SHALL not contain bearer tokens, database credentials, or raw artifact contents.

#### Scenario: Worker span identifies its service

- **WHEN** a worker exports telemetry without `OTEL_SERVICE_NAME`
- **THEN** its resource service name is `workbench-worker`
- **AND** attempt spans include the worker identifier and attempt id

#### Scenario: Worker telemetry omits credentials

- **WHEN** a worker authenticates and exports a request or error event
- **THEN** telemetry contains no worker token or database credential

### Requirement: Attempt traces cross the worker API

The control plane SHALL pass valid W3C trace context with a lease. A worker SHALL continue that trace for its attempt and stage spans. Worker reports SHALL return the trace context so control-plane processing can continue the same trace when no request context remains active.

#### Scenario: Leased work continues the control-plane trace

- **WHEN** the control plane leases an attempt with a valid trace context
- **THEN** the worker attempt span uses the same trace id with the lease request span as its parent

#### Scenario: Reported build result continues the attempt trace

- **WHEN** a worker reports a build artifact with its current trace context
- **THEN** the control plane's result-processing span continues that trace
