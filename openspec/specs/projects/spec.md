# projects Specification

## Purpose
Defines durable projects: their UUID identity, unique slug, repository and
stable deployment URL, and the HTTP contract for creating and reading them.

## Requirements

### Requirement: Project creation endpoint

The system SHALL expose `POST /api/projects` accepting a JSON object with an
optional `name` string. A successful request SHALL return `201` with the
created project, including its `id`, `slug`, `repository_url`, deployment
`url`, and `created_at`/`updated_at` timestamps.

#### Scenario: Create a named project

- **WHEN** a client posts `{"name":"Coffee Shop"}` to `/api/projects`
- **THEN** the response is `201` with a project whose slug is `coffee-shop`
- **AND** the project has a UUID `id`, a non-empty `repository_url`, and `url`
  equal to `/apps/projects/coffee-shop/`

#### Scenario: Create a project without a name

- **WHEN** a client posts `{}` to `/api/projects`
- **THEN** the response is `201` with a project whose slug is `project`, or a
  numeric suffix of it when `project` is already taken
- **AND** the project still has a UUID `id`, a non-empty `repository_url`, and a
  deployment `url`

#### Scenario: Reject a malformed creation body

- **WHEN** a client posts invalid JSON or a non-string `name` to `/api/projects`
- **THEN** the response is `400` with a JSON `error` field
- **AND** no project is created

### Requirement: Slug allocation

Project slugs SHALL be lowercase ASCII, hyphen-separated, at most 48 characters
including any numeric suffix, and unique across all projects. When the derived
slug is empty the system SHALL use `project`. When the derived slug already
exists the system SHALL append the smallest available numeric suffix (`-2`,
`-3`, and so on), truncating the base as needed so the result stays within 48
characters. A project's slug SHALL NOT change after creation.

#### Scenario: Distinct slugs for duplicate names

- **WHEN** two projects are created with the name `notes`
- **THEN** the first project's slug is `notes`
- **AND** the second project's slug is `notes-2`
- **AND** both projects have distinct ids, repositories, and deployment URLs

#### Scenario: Slug is fixed after creation

- **WHEN** a project is read again after one or more attempts have run
- **THEN** its slug and deployment URL are unchanged

### Requirement: Project identity

Every project SHALL have a server-generated UUID that is unique and never
reused. The project record SHALL include the id, slug, repository URL,
deployment URL, and creation and update timestamps.

#### Scenario: Same name yields different identities

- **WHEN** two projects are created with the same name
- **THEN** each project has a different UUID
- **AND** neither project's id changes when the other is read or updated

### Requirement: Project read and list

The system SHALL expose `GET /api/projects`, returning all projects newest
first, and `GET /api/projects/:id`, returning one project by UUID.

#### Scenario: List projects newest first

- **WHEN** two projects are created in sequence and a client calls
  `GET /api/projects`
- **THEN** the response is `200` with both projects
- **AND** the more recently created project appears first

#### Scenario: Read a project by id

- **WHEN** a client calls `GET /api/projects/:id` with the id returned at creation
- **THEN** the response is `200` with that project

#### Scenario: Unknown or invalid project id

- **WHEN** a client calls `GET /api/projects/:id` with an id that does not exist
- **THEN** the response is `404` with a JSON `error` field
- **WHEN** the id is not a UUID
- **THEN** the response is `400` with a JSON `error` field

### Requirement: Stable project deployment URL

Every project SHALL own a deployment URL of the form
`/apps/projects/<slug>/`. The URL SHALL be assigned at project creation and
SHALL NOT change when later attempts run. Project responses and each attempt's
deployment record SHALL report the same URL.

#### Scenario: URL stays stable across attempts

- **WHEN** two attempts are started on the same project and both reach
  `deployed`
- **THEN** both attempts report `deployment.url` equal to
  `/apps/projects/<project-slug>/`
- **AND** that URL matches the project's `url`

#### Scenario: URL exists before the first attempt

- **WHEN** a project is created and no attempt has run yet
- **THEN** the project response already reports its `/apps/projects/<slug>/`
  deployment URL
