# Spec Delta

## MODIFIED Requirements

### Requirement: Project creation endpoint

The system SHALL expose `POST /api/projects` accepting a JSON object with an
optional `name` string and an optional `repository_url` string. A supplied
`repository_url` attaches an existing repository instead of provisioning one. A
successful request SHALL return `201` with the created project, including its
`id`, `slug`, `repository_url`, `repository_origin`, deployment `url`, and
`created_at`/`updated_at` timestamps.

#### Scenario: Create a named project

- **WHEN** a client posts `{"name":"Coffee Shop"}` to `/api/projects`
- **THEN** the response is `201` with a project whose slug is `coffee-shop`
- **AND** the project has a UUID `id`, a non-empty `repository_url`, and `url`
  equal to `/apps/projects/coffee-shop/`
- **AND** its `repository_origin` is `managed`

#### Scenario: Create a project without a name

- **WHEN** a client posts `{}` to `/api/projects`
- **THEN** the response is `201` with a project whose slug is `project`, or a
  numeric suffix of it when `project` is already taken
- **AND** the project still has a UUID `id`, a non-empty `repository_url`, and a
  deployment `url`

#### Scenario: Attach an existing repository

- **WHEN** a client posts `{"name":"Workbench","repository_url":"<existing repo>"}`
- **THEN** the response is `201` with a project whose `repository_url` is the
  supplied value
- **AND** its `repository_origin` is `attached`

#### Scenario: Reject a malformed creation body

- **WHEN** a client posts invalid JSON, a non-string `name`, or a non-string
  `repository_url` to `/api/projects`
- **THEN** the response is `400` with a JSON `error` field
- **AND** no project is created

#### Scenario: Reject an unvalidated repository URL

- **WHEN** a client supplies a repository URL the active adapter does not accept
- **THEN** the response is an error with a JSON `error` field
- **AND** no project is created

### Requirement: Project identity

Every project SHALL have a server-generated UUID that is unique and never
reused. The project record SHALL include the id, slug, name, repository URL,
repository origin, deployment URL, creation and update timestamps, and a
deletion marker that is null until the project is soft-deleted. The repository
origin SHALL be `managed` for a project whose repository workbench created and
`attached` for a project bound to an existing repository.

#### Scenario: Same name yields different identities

- **WHEN** two projects are created with the same name
- **THEN** each project has a different UUID
- **AND** neither project's id changes when the other is read or updated

#### Scenario: Live projects have no deletion marker

- **WHEN** a project is created or renamed
- **THEN** its response includes `deleted_at` with a null value

#### Scenario: Origin is fixed after creation

- **WHEN** a project is read after creation
- **THEN** its `repository_origin` matches how its repository was obtained
- **AND** it does not change when the project is renamed
