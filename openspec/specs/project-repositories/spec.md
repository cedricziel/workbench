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
stays globally unique. A provisioned repository SHALL have a default branch
named `main` from the moment it is created, before any attempt runs. The
Forgejo adapter SHALL create it with `auto_init` and `default_branch`, and the
local adapter SHALL point `main` at a commit over the empty tree. If repository
provisioning fails, project creation SHALL fail and no project SHALL be
recorded.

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

#### Scenario: A provisioned repository has a default branch

- **WHEN** a project is created and no attempt has run
- **THEN** the repository has a `main` branch
- **AND** under the local adapter that branch holds no files and cloning the
  repository succeeds with an empty worktree

#### Scenario: Pull requests and workspaces find main after attempts only

- **WHEN** a project has only ever run attempts and a code workspace is opened
  and published
- **THEN** the workspace checkout is based on `main` and the pull request is
  opened against `main`, which exists

### Requirement: Every attempt commits and pushes

Each successful attempt SHALL write its generated files into a working tree
checked out from the project's repository, create exactly one commit containing
those files, and push that commit to the branch `attempt/<attempt id>` before
build and deployment. An attempt SHALL NOT push to the repository's default
branch, whatever that branch is called, and SHALL NOT force-push. A commit SHALL
be created even when the generated files are identical to the previous attempt.
Build artifacts, deployment output, and database files SHALL NOT be committed.

#### Scenario: First attempt creates an initial commit

- **WHEN** the first attempt on a project succeeds
- **THEN** the repository contains the branch `attempt/<attempt id>` whose
  commit holds the generated project files and has the default branch's commit
  as its parent
- **AND** the default branch points at the same commit as before the attempt
- **AND** no other branch was created or updated by the attempt

#### Scenario: A default branch with any name is left alone

- **WHEN** an attempt succeeds on an attached repository whose default branch
  is `trunk`
- **THEN** `trunk` points at the same commit as before the attempt
- **AND** the attempt branch's commit has that commit as its parent

#### Scenario: Repeat attempt adds a commit

- **WHEN** a second attempt on the same project generates identical content and
  succeeds
- **THEN** the repository contains two `attempt/<id>` branches, each with its
  own commit on top of the unmoved default branch

#### Scenario: Commit maps to an attempt

- **WHEN** an attempt succeeds
- **THEN** its commit message contains the attempt id
- **AND** the attempt's logs record that the commit was pushed and name the
  branch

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
- **THEN** reading the bare repository with a git client shows `main` at its
  provisioning commit and both attempt commits, one on each `attempt/<id>`
  branch

### Requirement: The factory repository is never attached

The system SHALL accept an optional `WORKBENCH_FACTORY_REPOSITORY`, either
`owner/repo` or a repository URL. It SHALL be normalised by removing the scheme,
host, a trailing `.git`, and trailing slashes, and lowercasing. When it is set,
attaching a repository whose normalised form equals it SHALL be refused with an
error that names the repository and says it is the repository workbench is built
from. When it is unset, no repository SHALL be refused on this ground. A value
that is not `owner/repo` after normalisation SHALL fail startup.

#### Scenario: Attaching the factory repository is refused

- **WHEN** `WORKBENCH_FACTORY_REPOSITORY` is `cedricziel/workbench` and a project
  is created attaching `https://<forge>/cedricziel/workbench.git`
- **THEN** creation fails with `refusing to attach cedricziel/workbench: that is
  the repository workbench is built from`
- **AND** no project is recorded

#### Scenario: Another repository is still accepted

- **WHEN** the same configuration is used and a project attaches
  `https://<forge>/cedricziel/other.git`
- **THEN** the project is created

#### Scenario: Unset refuses nothing

- **WHEN** `WORKBENCH_FACTORY_REPOSITORY` is unset
- **THEN** attaching any valid repository on the configured forge host succeeds

#### Scenario: CI sets it for the deployed factory

- **WHEN** the deploy job runs
- **THEN** it exports `WORKBENCH_FACTORY_REPOSITORY` as the workflow's
  repository and the deploy script forwards it to the app environment
