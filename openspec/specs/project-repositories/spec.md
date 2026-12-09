# project-repositories Specification

## Purpose
Defines the git repository every project owns: how it is provisioned on
Forgejo, how each attempt commits and pushes generated files, and how a local
bare-repository adapter supports development and tests without credentials.

## Requirements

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

### Requirement: Every attempt commits and pushes

Each successful attempt SHALL write its generated files into the project's git
working tree, create exactly one commit containing those files, and push the
commit to the project's repository before build and deployment. A commit SHALL
be created even when the generated files are identical to the previous attempt.
Build artifacts, deployment output, and database files SHALL NOT be committed.

#### Scenario: First attempt creates an initial commit

- **WHEN** the first attempt on a project succeeds
- **THEN** the repository's default branch contains one commit
- **AND** that commit contains the generated project files

#### Scenario: Repeat attempt adds a commit

- **WHEN** a second attempt on the same project generates identical content and
  succeeds
- **THEN** the repository's default branch contains two commits
- **AND** the second commit is reachable from the branch head

#### Scenario: Commit maps to an attempt

- **WHEN** an attempt succeeds
- **THEN** its commit message contains the attempt id
- **AND** the attempt's logs record that the commit was created and pushed

### Requirement: Repository failures fail the attempt

If writing, committing, or pushing to the repository fails, the attempt SHALL
end in `failed` with the repository error recorded. The project and its
repository SHALL remain readable, and no deployment SHALL be published for that
attempt.

#### Scenario: Push failure fails the attempt

- **WHEN** the repository rejects a push during an attempt
- **THEN** the attempt's stage becomes `failed`
- **AND** its error mentions the repository failure
- **AND** the attempt has no deployment

#### Scenario: Project survives a failed push

- **WHEN** an attempt fails while pushing
- **THEN** `GET /api/projects/:id` still returns the project
- **AND** a later attempt on the same project can still be started

### Requirement: Forgejo configuration

The repository backend SHALL be configurable through environment variables for
the Forgejo host, organization, repository name prefix, and access token:
`WORKBENCH_FORGEJO_HOST`, `WORKBENCH_FORGEJO_OWNER`,
`WORKBENCH_FORGEJO_REPO_PREFIX`, and `WORKBENCH_FORGEJO_TOKEN`.

#### Scenario: Repositories are created in the configured organization

- **WHEN** `WORKBENCH_FORGEJO_HOST` and `WORKBENCH_FORGEJO_OWNER` are set and a
  project is created
- **THEN** the project's `repository_url` points at the configured host and
  organization
- **AND** the repository name starts with `WORKBENCH_FORGEJO_REPO_PREFIX`
- **AND** no repository is created in a personal namespace

#### Scenario: Organization provisioning failure is explicit

- **WHEN** the configured organization does not exist or the token lacks
  `write:organization`
- **THEN** project creation fails with an error naming the organization and the
  required scope
- **AND** no project is recorded

#### Scenario: Token is never exposed

- **WHEN** a project or attempt is read over HTTP or MCP
- **THEN** no response or log line contains the configured Forgejo token

### Requirement: Local bare-repository adapter

When no Forgejo host is configured, the system SHALL use a local bare-repository
adapter under `WORKBENCH_DATA_DIR` as the default for development and tests. The
adapter SHALL create and push to bare repositories using local paths and SHALL
require no credentials or network access.

#### Scenario: Attempts succeed without credentials

- **WHEN** no Forgejo environment variables are set and an attempt is started
- **THEN** the attempt commits and pushes successfully
- **AND** the project's `repository_url` identifies a local bare repository
- **AND** the attempt can reach `deployed`

#### Scenario: Local repository holds the attempt history

- **WHEN** two attempts succeed under the local adapter
- **THEN** reading the bare repository with a git client shows both commits on
  the default branch
