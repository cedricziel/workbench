# projects Specification

## Purpose
Defines durable projects: their UUID identity, unique slug, repository and
stable deployment URL, and the HTTP contract for creating and reading them.

## Requirements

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

### Requirement: Slug allocation

Project slugs SHALL be lowercase ASCII, hyphen-separated, at most 48 characters
including any numeric suffix, and unique within their org. When the derived slug
is empty the system SHALL use `project`. When the derived slug already exists in
the org the system SHALL append the smallest available numeric suffix (`-2`,
`-3`, and so on), truncating the base as needed so the result stays within 48
characters. A project's slug SHALL NOT change after creation.

#### Scenario: Distinct slugs for duplicate names

- **WHEN** two projects are created with the name `notes` in one org
- **THEN** the first project's slug is `notes`
- **AND** the second project's slug is `notes-2`
- **AND** both projects have distinct ids, repositories, and deployment URLs

#### Scenario: The same slug in two orgs

- **WHEN** org A and org B each create a project named `notes`
- **THEN** both projects have the slug `notes`
- **AND** their repository URLs and deployment URLs differ

#### Scenario: Slug is fixed after creation

- **WHEN** a project is read again after one or more attempts have run
- **THEN** its slug and deployment URL are unchanged

### Requirement: Project identity

Every project SHALL have a server-generated UUID that is unique and never
reused. The project record SHALL include the id, its owning `org_id`, slug, name,
repository URL, deployment URL, creation and update timestamps, and a deletion
marker that is null until the project is soft-deleted.

#### Scenario: Same name yields different identities

- **WHEN** two projects are created with the same name
- **THEN** each project has a different UUID
- **AND** neither project's id changes when the other is read or updated

#### Scenario: Live projects have no deletion marker

- **WHEN** a project is created or renamed
- **THEN** its response includes `deleted_at` with a null value

### Requirement: Project read and list

The system SHALL expose `GET /api/orgs/:org_id/projects`, returning that org's
live projects newest first to any member, and `GET /api/projects/:id`, returning
one live project by UUID to a member of its org. Soft-deleted projects SHALL NOT
appear in either response. A caller who is not a member of the project's org
SHALL receive `404` from both.

#### Scenario: List projects newest first

- **WHEN** two projects are created in sequence and a member calls
  `GET /api/orgs/:org_id/projects`
- **THEN** the response is `200` with both projects
- **AND** the more recently created project appears first

#### Scenario: Read a project by id

- **WHEN** a member calls `GET /api/projects/:id` with the id returned at
  creation
- **THEN** the response is `200` with that project

#### Scenario: Deleted projects are hidden

- **WHEN** a project is soft-deleted and a member calls the org's project list
  and `GET /api/projects/:id`
- **THEN** the list does not contain the project
- **AND** the by-id read returns `404` with a JSON `error` field

#### Scenario: Unknown or invalid project id

- **WHEN** a client calls `GET /api/projects/:id` with an id that does not exist
- **THEN** the response is `404` with a JSON `error` field
- **WHEN** the id is not a UUID
- **THEN** the response is `400` with a JSON `error` field

#### Scenario: A foreign project reads as missing

- **WHEN** a member of another org calls `GET /api/projects/:id`
- **THEN** the response is `404`

### Requirement: Stable project deployment URL

Every project SHALL own a deployment URL of the form
`/apps/<org-slug>/<project-slug>/`. The URL SHALL be assigned at project
creation and SHALL NOT change when later attempts run or the org is renamed.
Project responses and each attempt's deployment record SHALL report the same
URL.

#### Scenario: URL stays stable across attempts

- **WHEN** two attempts are started on the same project and both reach
  `deployed`
- **THEN** both attempts report `deployment.url` equal to
  `/apps/<org-slug>/<project-slug>/`
- **AND** that URL matches the project's `url`

#### Scenario: URL exists before the first attempt

- **WHEN** a project is created and no attempt has run yet
- **THEN** the project response already reports its
  `/apps/<org-slug>/<project-slug>/` deployment URL

### Requirement: Project rename endpoint

The system SHALL expose `PATCH /api/projects/:id` accepting a JSON object with a
required non-empty `name` string. A successful request SHALL return `200` with
the updated project and SHALL advance `updated_at`. Renaming SHALL change only
the display name; the slug, repository URL, and deployment URL SHALL NOT change.
An unknown or deleted project SHALL return `404`; a caller outside the project's
org SHALL return `404`; an empty name, an unknown field, or invalid JSON SHALL
return `400`.

#### Scenario: Rename a project

- **WHEN** a member patches `{"name":"Roastery"}` to `/api/projects/:id` for a
  live project named `Coffee Shop`
- **THEN** the response is `200` with `name` equal to `Roastery`
- **AND** the project's `slug` and `url` are unchanged
- **AND** `GET /api/projects/:id` returns the same name

#### Scenario: Reject an invalid rename

- **WHEN** a client sends a blank name or an unknown field to
  `PATCH /api/projects/:id`
- **THEN** the response is `400` with a JSON `error` field
- **AND** the stored name is unchanged

#### Scenario: Rename a missing project

- **WHEN** a client patches a project id that does not exist or was soft-deleted
- **THEN** the response is `404` with a JSON `error` field

### Requirement: Project soft delete endpoint

The system SHALL expose `DELETE /api/projects/:id`. A successful request SHALL
mark the project deleted, SHALL return `200` with the project including a
non-null `deleted_at`, and SHALL NOT remove the project record, its attempts, its
repository, or its deployed files. A second delete of the same project, an
unknown id, an invalid id, or a caller outside the project's org SHALL return an
error response and SHALL NOT create or modify another project.

#### Scenario: Soft-delete a project

- **WHEN** a member deletes a live project
- **THEN** the response is `200` and `deleted_at` is not null
- **AND** the project no longer appears in the org's project list
- **AND** its app URL returns `404`

#### Scenario: Repeat delete is rejected

- **WHEN** a client deletes an already deleted project
- **THEN** the response is `404` with a JSON `error` field
- **AND** the original `deleted_at` value is unchanged

#### Scenario: Deleted project accepts no new attempts

- **WHEN** a client posts an attempt to a soft-deleted project
- **THEN** the response is `404` with a JSON `error` field
- **AND** no attempt is created

### Requirement: New projects seed a default board

Creating a project SHALL create its default board in the same operation:
`Backlog`, `In progress`, and `Done`, in that order. `In progress` SHALL
auto-start work, route success to `Done`, and allow three automatic retries.
The other two stages SHALL neither auto-start nor route success.

The project response SHALL be unchanged; the seeded stages are visible through
the board read.

#### Scenario: Default board exists at creation

- **WHEN** a project is created
- **THEN** its board contains `Backlog`, `In progress`, and `Done` in order
- **AND** no manual stage setup is required before creating work

#### Scenario: Seeding does not change the project payload

- **WHEN** a project is created and read back
- **THEN** its id, slug, name, repository URL, deployment URL, timestamps, and
  deletion marker match the existing project contract
