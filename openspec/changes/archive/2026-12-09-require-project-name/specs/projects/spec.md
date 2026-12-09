## MODIFIED Requirements

### Requirement: Project creation endpoint

The system SHALL expose `POST /api/orgs/:org_id/projects` accepting a JSON
object with a required `name` string and an optional `repository_url` string.
The `name` SHALL contain at least one non-whitespace character after trimming.
The caller SHALL be a member of the org; a non-member SHALL receive `404`. A
successful request SHALL return `201` with the created project, including its
`id`, `org_id`, `slug`, `repository_url`, deployment `url`, and
`created_at`/`updated_at` timestamps. A request rejected for a missing or blank
name SHALL create no project or repository.

#### Scenario: Create a named project

- **WHEN** a member of org `acme` posts `{"name":"Coffee Shop"}` to
  `/api/orgs/<acme-id>/projects`
- **THEN** the response is `201` with a project whose slug is `coffee-shop`
- **AND** the project has a UUID `id`, `org_id` equal to `acme`, a non-empty
  `repository_url`, and `url` equal to `/apps/acme/coffee-shop/`

#### Scenario: Create a project without a name

- **WHEN** a member posts `{}`, `{"name":""}`, or `{"name":"   "}` to the
  org's project collection
- **THEN** the response is `400` with a JSON `error` field
- **AND** no project or repository is created

#### Scenario: Reject a malformed creation body

- **WHEN** a member posts invalid JSON or a non-string `name` to the collection
- **THEN** the response is `400` with a JSON `error` field
- **AND** no project is created

#### Scenario: A non-member cannot create

- **WHEN** a caller posts a project to an org they do not belong to
- **THEN** the response is `404`
- **AND** no project is created
