# Spec Delta

## ADDED Requirements

### Requirement: Stage an isolated deployment candidate

The container `Deployer` SHALL pull the image by digest and start a candidate with the validated app spec's resource limits and environment contract. The candidate SHALL have no host mounts and SHALL run on an isolated network with policy that blocks access to the factory control plane, worker hosts, and other projects. `stage` SHALL wait for the configured health check and SHALL return only after it succeeds.

#### Scenario: Healthy candidate stages

- **WHEN** the runtime starts a candidate and its health check succeeds before the timeout
- **THEN** `stage` returns deployment metadata for the candidate
- **AND** the candidate is not yet the production target

#### Scenario: Unhealthy candidate is discarded

- **WHEN** the candidate fails its health check or exceeds the health timeout
- **THEN** `stage` removes the candidate
- **AND** the active deployment remains unchanged

### Requirement: Activate, deactivate, and roll back deployments

The `Deployer` SHALL make a staged candidate current only during `activate`. It SHALL support deactivation and rollback to the last healthy deployment. A failed stage or activation SHALL NOT remove the last healthy deployment. Container runtime configuration SHALL select either the worker build host or a separately configured runtime host.

#### Scenario: Activate a staged candidate

- **WHEN** the factory activates a healthy staged deployment
- **THEN** ingress routes the production project hostname to that candidate
- **AND** the previous healthy deployment remains available for rollback

#### Scenario: Roll back activation

- **WHEN** activation fails or an operator requests rollback
- **THEN** ingress returns to the previous healthy deployment
- **AND** the failed candidate is not reported as current

#### Scenario: Deactivate a project

- **WHEN** the factory deactivates a project with an active candidate
- **THEN** ingress stops routing production traffic to that candidate
- **AND** the deployment remains available only according to the retention policy

### Requirement: Bound running app resources and lifetime

Every container SHALL receive CPU, memory, process, and ephemeral storage limits from the validated app spec and operator ceilings. Preview deployments SHALL expire after the configured preview lifetime and SHALL be removed without affecting production. The runtime SHALL not mount host files or expose its socket to app containers.

#### Scenario: Expire a preview candidate

- **WHEN** a preview reaches its configured expiry time
- **THEN** the runtime removes the candidate and its preview route
- **AND** the production deployment remains unchanged
