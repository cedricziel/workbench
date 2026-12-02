# Spec Delta

## MODIFIED Requirements

### Requirement: Attempt retrieval and listing

The system SHALL expose `GET /api/projects/:id/attempts`, returning that live
project's attempts newest first, and `GET /api/attempts/:id`, returning one
attempt by UUID when its project is live. Listing SHALL NOT include attempts
from other projects or from soft-deleted projects.

#### Scenario: Attempts are isolated per project

- **WHEN** an attempt is started on project A and another on project B
- **THEN** `GET /api/projects/:id/attempts` for A returns only A's attempt
- **AND** the same call for B returns only B's attempt

#### Scenario: Poll one attempt by id

- **WHEN** a client calls `GET /api/attempts/:id` with an attempt id
- **THEN** the response is `200` with that attempt, including its current stage,
  logs, error, and deployment
- **WHEN** the id is unknown
- **THEN** the response is `404` with a JSON `error` field
- **WHEN** the id is not a UUID
- **THEN** the response is `400` with a JSON `error` field

#### Scenario: Attempts of a deleted project are hidden

- **WHEN** a project with attempts is soft-deleted
- **THEN** `GET /api/projects/:id/attempts` returns `404`
- **AND** `GET /api/attempts/:id` for one of its attempts returns `404`
- **AND** the attempt rows remain stored for a future restore
