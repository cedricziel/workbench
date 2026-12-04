## MODIFIED Requirements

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
- **THEN** the repository contains the branch `attempt/<attempt id>` with one
  commit holding the generated project files
- **AND** no other branch was created or updated by the attempt

#### Scenario: A default branch with any name is left alone

- **WHEN** an attempt succeeds on an attached repository whose default branch is
  `trunk`
- **THEN** `trunk` points at the same commit as before the attempt
- **AND** the attempt branch's commit has that commit as its parent

#### Scenario: Repeat attempt adds a commit

- **WHEN** a second attempt on the same project generates identical content and
  succeeds
- **THEN** the repository contains two `attempt/<id>` branches, each with its
  own commit

#### Scenario: Commit maps to an attempt

- **WHEN** an attempt succeeds
- **THEN** its commit message contains the attempt id
- **AND** the attempt's logs record that the commit was pushed and name the
  branch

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
- **THEN** reading the bare repository with a git client shows both commits, one
  on each `attempt/<id>` branch

## ADDED Requirements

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
