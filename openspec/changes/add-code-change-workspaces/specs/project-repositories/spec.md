# Spec Delta

## MODIFIED Requirements

### Requirement: Repository provisioning

Creating a project SHALL provision a git repository for it and record the
repository URL on the project, unless the creation request supplies an existing
repository URL. A supplied URL SHALL be recorded as-is, SHALL mark the project
as attached, and SHALL NOT cause any repository to be created. For a provisioned
repository, the repository name SHALL be the configured prefix followed by the
project slug. If provisioning fails, project creation SHALL fail and no project
SHALL be recorded.

#### Scenario: Project creation provisions a repository

- **WHEN** a project with slug `coffee-shop` is created without a repository URL
- **THEN** a repository exists for that project
- **AND** the project response contains a non-empty `repository_url` that
  identifies that repository
- **AND** its `repository_origin` is `managed`

#### Scenario: Attaching an existing repository provisions nothing

- **WHEN** a project is created with an existing repository URL
- **THEN** the project response contains that exact `repository_url`
- **AND** its `repository_origin` is `attached`
- **AND** no repository is created or modified

#### Scenario: Provisioning failure creates no project

- **WHEN** the repository backend rejects repository creation
- **THEN** the project creation request returns an error
- **AND** listing projects does not show the failed project

#### Scenario: An unusable attached URL creates no project

- **WHEN** the supplied repository URL fails validation
- **THEN** the project creation request returns an error
- **AND** listing projects does not show the failed project

## ADDED Requirements

### Requirement: Attached repository rules

An attached repository URL SHALL be validated by the active repository adapter
before a project is recorded. The Forgejo adapter SHALL accept only URLs whose
scheme and host match the configured forge host. The local adapter SHALL accept
only absolute local paths or `file` URLs. A repository URL SHALL belong to at
most one project. Attaching SHALL NOT create, delete, rename, or configure the
repository on the forge.

Deleting an attached project SHALL only soft-delete the project; the repository
and its history SHALL remain untouched. A repository token SHALL NOT appear in a
project, error, or log line.

#### Scenario: Attaching a repository on another host is rejected

- **WHEN** a client supplies a repository URL whose host is not the configured
  forge host
- **THEN** the response is `400` with a JSON `error`
- **AND** no project is recorded

#### Scenario: A repository cannot be attached twice

- **WHEN** a client attaches a repository URL that is already attached to
  another project
- **THEN** the response is `409` with a JSON `error`
- **AND** the first project is unchanged

#### Scenario: Deleting an attached project keeps the repository

- **WHEN** an attached project is deleted
- **THEN** the project disappears from reads
- **AND** the repository still contains its commits
- **AND** no repository delete request is made

#### Scenario: The local adapter accepts a local repository

- **WHEN** no forge is configured and a client attaches an absolute path to a
  local git repository
- **THEN** the project is created with that path as its `repository_url`
