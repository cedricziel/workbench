## MODIFIED Requirements

### Requirement: Project creation endpoint

The system SHALL expose `POST /api/projects` accepting a JSON object with a
required `name` string and an optional `repository_url` string. The `name`
SHALL contain at least one non-whitespace character after trimming. A
successful request SHALL return `201` with the created project, including its
`id`, `slug`, `repository_url`, deployment `url`, and `created_at`/`updated_at`
timestamps. A request that is rejected SHALL create no project, no repository,
and no data directory.

#### Scenario: Create a named project

- **WHEN** a client posts `{"name":"Coffee Shop"}` to `/api/projects`
- **THEN** the response is `201` with a project whose slug is `coffee-shop`
- **AND** the project has a UUID `id`, a non-empty `repository_url`, and `url`
  equal to `/apps/projects/coffee-shop/`

#### Scenario: Create a project without a name

- **WHEN** a client posts `{}`, `{"name":""}`, or `{"name":"   "}` to
  `/api/projects`, with or without a `repository_url`
- **THEN** the response is `400` with a JSON `error` field
- **AND** no project row, repository, or data directory is created

#### Scenario: Reject a malformed creation body

- **WHEN** a client posts invalid JSON or a non-string `name` to `/api/projects`
- **THEN** the response is `400` with a JSON `error` field
- **AND** no project is created
