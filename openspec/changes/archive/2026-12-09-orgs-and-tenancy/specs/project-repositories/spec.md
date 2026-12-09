# Spec Delta

## MODIFIED Requirements

### Requirement: Repository provisioning

Creating a project SHALL provision a git repository for it and record the
repository URL on the project. The repository name SHALL be the configured
prefix followed by the org slug and the project slug, joined by a hyphen, so it
stays globally unique. If repository provisioning fails, project creation SHALL
fail and no project SHALL be recorded.

#### Scenario: Project creation provisions a repository

- **WHEN** a project with slug `coffee-shop` is created in org `acme`
- **THEN** a repository exists for that project
- **AND** the project response contains a non-empty `repository_url` that
  identifies that repository
- **AND** two orgs may each create a project named `coffee-shop` without
  colliding on a repository

#### Scenario: Provisioning failure creates no project

- **WHEN** the repository backend rejects repository creation
- **THEN** the project creation request returns an error
- **AND** listing projects does not show the failed project
