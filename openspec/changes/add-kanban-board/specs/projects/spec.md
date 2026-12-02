# Spec Delta

## ADDED Requirements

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
