# Spec Delta

## ADDED Requirements

### Requirement: Custom hostnames route only to production deployments

A verified custom hostname with a valid installed certificate SHALL route to the project's active production deployment through `Ingress`. The hostname SHALL remain separate from the factory origin and SHALL NOT receive factory session cookies. Attempt previews SHALL continue using their apps-domain hostnames.

#### Scenario: Serve the active deployment on a custom hostname
- **WHEN** a project has an active deployment and an attached domain is verified with a valid certificate
- **THEN** requests to the custom hostname reach that active deployment
- **AND** the factory session cookie is not forwarded

#### Scenario: Change production deployment
- **WHEN** a newer attempt activates successfully
- **THEN** the project's custom hostnames route to the new active deployment
- **AND** a failed attempt leaves their current production target unchanged

#### Scenario: Preview remains on the apps domain
- **WHEN** a project with an attached custom domain stages an attempt preview
- **THEN** the preview hostname remains attempt-scoped on the configured apps domain
- **AND** no custom hostname is redirected to the preview
