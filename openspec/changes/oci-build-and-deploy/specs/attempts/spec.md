# Spec Delta

## ADDED Requirements

### Requirement: Attempt builds publish an immutable image

During `building`, an attempt SHALL validate the repository app spec, build an OCI image, and push it to the configured registry by digest. A build or push failure SHALL fail the attempt before deployment staging.

#### Scenario: Build publishes a digest

- **WHEN** an attempt has a valid app spec and its image build and registry push succeed
- **THEN** the attempt's build result contains the immutable image digest

#### Scenario: Build failure stops deployment

- **WHEN** app spec validation, image build, or registry push fails
- **THEN** the attempt becomes `failed`
- **AND** no deployment is staged

### Requirement: Attempt activates a healthy deployment candidate

During `deploying`, an attempt SHALL stage a healthy candidate and activate it through ingress. It SHALL report `deployed` only after production activation succeeds. A failure before successful activation SHALL preserve the current production deployment.

#### Scenario: Successful attempt reaches deployed

- **WHEN** an attempt is started with a valid prompt and all adapters succeed
- **THEN** the attempt's stage becomes `deployed` only after production activation succeeds
- **AND** its deployment reports an immutable image digest, adapter name, target, and the project's stable production URL

#### Scenario: Deployment failure preserves the current app

- **WHEN** candidate health check or production activation fails
- **THEN** the attempt becomes `failed`
- **AND** the previous production deployment remains active
