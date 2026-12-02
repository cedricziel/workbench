# Spec Delta

## ADDED Requirements

### Requirement: Durable sessions

Authentication sessions SHALL be stored in the SQLite database under
`WORKBENCH_DATA_DIR` alongside projects and attempts. A stored session SHALL
retain its identifier, identity fields, optional ID token, creation time, and
expiry. Sessions SHALL survive a process restart until they expire, and expired
sessions SHALL be rejected and removed.

#### Scenario: Sessions survive a restart

- **WHEN** a user logs in and the server restarts against the same data
  directory
- **THEN** the existing session cookie still authenticates

#### Scenario: Expired sessions are pruned

- **WHEN** a session's expiry has passed and it is read or the server starts
- **THEN** it is treated as absent and removed from storage

#### Scenario: Fresh database includes sessions

- **WHEN** the server starts with an empty data directory while authentication
  is enabled
- **THEN** the schema includes session storage
- **AND** no migration or import of an older layout is performed
