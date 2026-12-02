# Spec Delta

## ADDED Requirements

### Requirement: Soft-deleted projects are not served

A project that has been soft-deleted SHALL NOT serve its deployment at
`/apps/projects/<slug>/` or any nested path. The response SHALL be `404` even
though the deployment files remain on disk.

#### Scenario: Deleted app URL returns not found

- **WHEN** a project has deployed content and is then soft-deleted
- **THEN** `GET /apps/projects/<slug>/` returns `404`
- **AND** `GET /apps/projects/<slug>/<asset>` returns `404`

#### Scenario: Deleting one project leaves others live

- **WHEN** two projects have deployed content and one is soft-deleted
- **THEN** the deleted project's URL returns `404`
- **AND** the other project's URL still serves its content
