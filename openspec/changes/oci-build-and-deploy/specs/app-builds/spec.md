# Spec Delta

## ADDED Requirements

### Requirement: Generated repositories declare an app contract

Each generated repository SHALL contain a versioned `workbench.app.toml` app spec. The spec SHALL declare runtime kind, listen port, health check, environment variable schema, and CPU, memory, and storage requests and limits. The factory SHALL validate the spec before building and SHALL reject unknown fields, unsupported runtime kinds, ports below 1024 or above 65535, unsafe paths, and invalid resource bounds.

#### Scenario: Validate a web app spec

- **WHEN** a generated repository declares a supported web runtime with a valid port, health check, env schema, and resource bounds
- **THEN** the factory produces a typed app spec for the builder

#### Scenario: Reject an invalid app spec

- **WHEN** a generated repository omits a required field or declares an invalid field value
- **THEN** the attempt fails during build validation
- **AND** no image is pushed or deployment is staged

### Requirement: Build an OCI image in an isolated sandbox

The `Builder` SHALL build an OCI image from the validated app spec and repository tree inside a disposable sandbox. The build sandbox SHALL have no host mounts, Docker socket, factory credentials, or customer secrets. It SHALL enforce configured CPU, memory, disk, process, and wall-clock limits and SHALL use restricted network egress. The factory SHALL treat the source, build instructions, and resulting image as untrusted.

#### Scenario: Build without host access

- **WHEN** the builder receives a valid app spec and source tree
- **THEN** it builds an OCI image inside the configured sandbox
- **AND** no host path or container runtime socket is mounted into the sandbox

#### Scenario: Enforce build limits

- **WHEN** a build exceeds a configured resource or time limit
- **THEN** the sandbox stops the build and returns a bounded failure
- **AND** the factory does not publish an image

### Requirement: Push immutable image references to a registry

The factory SHALL push a successful image to the configured OCI registry and SHALL identify it by a content digest. The default registry SHALL be the configured Forgejo container registry. Registry credentials SHALL remain outside the build sandbox, and the sandbox SHALL NOT push directly.

#### Scenario: Record a pushed image digest

- **WHEN** a successful build is pushed
- **THEN** the builder result includes the registry reference and immutable digest
- **AND** the attempt records that reference for deployment

#### Scenario: Registry push fails

- **WHEN** the registry rejects an image push
- **THEN** the attempt fails before deployment staging
- **AND** no mutable tag is used as the deployment identity
