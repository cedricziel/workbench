# Spec Delta

## ADDED Requirements

### Requirement: Durable tenancy storage

The system SHALL persist orgs, memberships, invites and API tokens in the
SQLite database under `WORKBENCH_DATA_DIR`, alongside projects and attempts.

A stored org SHALL retain its id, slug, name, creator, timestamps and deletion
marker. A stored membership SHALL retain its org, subject, username, role and
creation time. A stored invite SHALL retain its org, invited role, token hash,
creator, expiry, and redemption actor and time. A stored token SHALL retain its
owner subject, name, token hash, creation time and revocation time.

The schema SHALL be created when missing, with a unique constraint on org slug,
on the membership pair of org and subject, and on token hash. The system SHALL
NOT import tenancy data from any earlier layout.

#### Scenario: Membership survives a restart

- **WHEN** an org and a membership are created, the server restarts on the same
  data directory
- **THEN** the member still sees the org in `GET /api/orgs`
- **AND** the role is unchanged

#### Scenario: A revoked token stays revoked

- **WHEN** a token is revoked and the server restarts
- **THEN** presenting it still returns `401`

#### Scenario: A fresh data directory has the tables

- **WHEN** the server starts with an empty `WORKBENCH_DATA_DIR`
- **THEN** the schema includes orgs, memberships, invites and tokens
- **AND** no org exists until one is created

### Requirement: Deleted orgs keep their records

Soft-deleting an org SHALL keep its memberships, invites and projects. Tenancy
reads for a deleted org SHALL return `404`.

#### Scenario: A deleted org is not listed

- **WHEN** an owner deletes an org with no live project
- **THEN** `GET /api/orgs` no longer contains it
- **AND** its membership and invite rows remain stored
