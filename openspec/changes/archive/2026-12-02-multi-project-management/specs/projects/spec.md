# Spec Delta

## MODIFIED Requirements

### Requirement: Project identity

Every project SHALL have a server-generated UUID that is unique and never
reused. The project record SHALL include the id, slug, name, repository URL,
deployment URL, creation and update timestamps, and a deletion marker that is
null until the project is soft-deleted.

#### Scenario: Same name yields different identities

- **WHEN** two projects are created with the same name
- **THEN** each project has a different UUID
- **AND** neither project's id changes when the other is read or updated

#### Scenario: Live projects have no deletion marker

- **WHEN** a project is created or renamed
- **THEN** its response includes `deleted_at` with a null value

### Requirement: Project read and list

The system SHALL expose `GET /api/projects`, returning all live projects newest
first, and `GET /api/projects/:id`, returning one live project by UUID.
Soft-deleted projects SHALL NOT appear in either response.

#### Scenario: List projects newest first

- **WHEN** two projects are created in sequence and a client calls
  `GET /api/projects`
- **THEN** the response is `200` with both projects
- **AND** the more recently created project appears first

#### Scenario: Read a project by id

- **WHEN** a client calls `GET /api/projects/:id` with the id returned at creation
- **THEN** the response is `200` with that project

#### Scenario: Deleted projects are hidden

- **WHEN** a client soft-deletes a project and then calls `GET /api/projects`
  and `GET /api/projects/:id`
- **THEN** the list does not contain the project
- **AND** the by-id read returns `404` with a JSON `error` field

#### Scenario: Unknown or invalid project id

- **WHEN** a client calls `GET /api/projects/:id` with an id that does not exist
- **THEN** the response is `404` with a JSON `error` field
- **WHEN** the id is not a UUID
- **THEN** the response is `400` with a JSON `error` field

## ADDED Requirements

### Requirement: Project rename endpoint

The system SHALL expose `PATCH /api/projects/:id` accepting a JSON object with a
required non-empty `name` string. A successful request SHALL return `200` with
the updated project and SHALL advance `updated_at`. Renaming SHALL change only
the display name; the slug, repository URL, and deployment URL SHALL NOT change.
An unknown or deleted project SHALL return `404`; an empty name, an unknown
field, or invalid JSON SHALL return `400`.

#### Scenario: Rename a project

- **WHEN** a client patches `{"name":"Roastery"}` to `/api/projects/:id` for a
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
unknown id, or an invalid id SHALL return an error response and SHALL NOT create
or modify another project.

#### Scenario: Soft-delete a project

- **WHEN** a client deletes a live project
- **THEN** the response is `200` and `deleted_at` is not null
- **AND** the project no longer appears in `GET /api/projects`
- **AND** its app URL returns `404`

#### Scenario: Repeat delete is rejected

- **WHEN** a client deletes an already deleted project
- **THEN** the response is `404` with a JSON `error` field
- **AND** the original `deleted_at` value is unchanged

#### Scenario: Deleted project accepts no new attempts

- **WHEN** a client posts an attempt to a soft-deleted project
- **THEN** the response is `404` with a JSON `error` field
- **AND** no attempt is created
