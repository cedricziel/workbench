# Spec Delta

## Purpose

Gives a conversation an editable checkout of its project's repository, with
bounded file, diff, and check operations and a pull-request publish step, so the
factory can change real code without touching `main` or deploying.

## ADDED Requirements

### Requirement: Workspace lifecycle

The system SHALL open at most one workspace per conversation thread. Opening a
workspace for a thread that is associated with a project SHALL check the
project's repository out into a directory under `WORKBENCH_DATA_DIR`, record the
workspace with its thread, project, base commit, and status, and return it.
Opening again for the same thread SHALL return the existing open workspace
without a second checkout. Opening for an unknown thread SHALL return `404`;
opening for a thread that has no project SHALL return `409`.

Closing a workspace SHALL remove its checkout directory best-effort and mark it
closed. Closing an already closed workspace SHALL succeed without further
change. Every file, diff, check, and publish operation on a closed workspace
SHALL fail as a conflict.

A workspace SHALL retain its id, thread id, project id, base commit, branch,
pull-request URL, status, and timestamps across a server restart. When the
checkout directory is missing at the start of an operation, the workspace SHALL
be checked out again from the project repository instead of failing.

#### Scenario: Open a workspace for a scoped thread

- **WHEN** a client opens a workspace for a thread associated with a project
- **THEN** the response is `201` with a workspace whose status is `open`
- **AND** the checkout contains the project's default branch
- **AND** its `pull_request_url` is null

#### Scenario: Opening twice is idempotent

- **WHEN** a client opens a workspace twice for the same thread
- **THEN** both responses describe the same workspace id
- **AND** no second checkout replaces the first

#### Scenario: A thread without a project is refused

- **WHEN** a client opens a workspace for a thread with no project
- **THEN** the response is `409` with a JSON `error`
- **AND** no checkout is created

#### Scenario: Close removes the checkout

- **WHEN** a client closes an open workspace
- **THEN** the workspace status becomes `closed`
- **AND** a later file read for it fails as a conflict

#### Scenario: Workspaces survive a restart

- **WHEN** the server restarts and the checkout directory still exists
- **THEN** the workspace is returned with the same id, branch, and
  pull-request URL

### Requirement: Workspace file operations

The system SHALL provide list, read, write, and delete operations scoped to an
open workspace. Every path SHALL be interpreted relative to the workspace root.
Absolute paths, parent traversal, and symlinks that resolve outside the root
SHALL be rejected. Paths under `.git` SHALL NOT be readable, writable, or
deletable through these operations.

Listing SHALL return file and directory entries without following symlinks and
SHALL be capped. Reading SHALL return UTF-8 text only, reject content containing
a NUL byte, and reject files larger than the read limit. Writing SHALL create
missing parent directories, replace existing files, and reject content larger
than the write limit. Deleting SHALL remove a file or an empty directory and
SHALL fail when the target does not exist.

#### Scenario: Read and write a file

- **WHEN** a client writes `src/main.rs` and then reads it back
- **THEN** the read returns the exact content written
- **AND** the file exists inside the workspace checkout only

#### Scenario: Traversal is rejected

- **WHEN** a client requests `../secret` or an absolute path
- **THEN** the operation returns an error
- **AND** no file outside the checkout is read or written

#### Scenario: Repository metadata is protected

- **WHEN** a client tries to write `.git/config`
- **THEN** the operation returns an error
- **AND** the file is unchanged

#### Scenario: Oversized content is refused

- **WHEN** a client writes or reads content above the configured limit
- **THEN** the operation returns an error
- **AND** the checkout is unchanged

### Requirement: Workspace diff

The system SHALL return the difference between the workspace checkout and its
base commit. The result SHALL include modified and untracked paths and a
unified diff for tracked text files, capped so a large repository cannot flood a
conversation. Producing a diff SHALL NOT commit, stage, or discard changes.

#### Scenario: Edited file appears in the diff

- **WHEN** a file in the workspace is modified
- **THEN** the diff names the path
- **AND** the diff contains the changed lines
- **AND** no commit is created

#### Scenario: New file is visible as untracked

- **WHEN** a new file is written into the workspace
- **THEN** the diff result lists the path as untracked

### Requirement: Bounded workspace checks

The system SHALL run exactly one named check per request in the workspace root:
the repository's formatting check, lint check, or test suite. The check SHALL be
selected by name, not by a caller-supplied command line, and SHALL NOT use a
shell. Each check SHALL have a bounded timeout they can be terminated at, SHALL
return its exit code and a capped tail of combined output, and SHALL make no
change to the checkout.

The child environment SHALL contain only what the toolchain needs to run; it
SHALL NOT inherit the database URL, forge token, model key, authentication
secrets, or session material.

#### Scenario: A passing check reports success

- **WHEN** a client runs the test check on a checkout whose tests pass
- **THEN** the result contains exit code `0`
- **AND** output is present without being truncated to empty

#### Scenario: A failing check reports the failure

- **WHEN** a client runs the lint check on a checkout with a lint error
- **THEN** the result contains a non-zero exit code
- **AND** the output tail names the failing file

#### Scenario: An unknown check is refused

- **WHEN** a client asks for a check name outside the supported set
- **THEN** the operation returns an error
- **AND** no process is started

#### Scenario: Secrets are not visible to the check

- **WHEN** a check runs
- **THEN** the configured database URL, forge token, and model key are absent
  from its environment

#### Scenario: A slow check is terminated

- **WHEN** a check exceeds its timeout
- **THEN** the process is terminated
- **AND** the result reports the timeout

### Requirement: Publish a pull request

Publishing SHALL require at least one change in the workspace. It SHALL commit
the checkout, push a branch under `workbench/`, open a pull request against the
repository's `main` branch, and store the pull-request URL on the workspace. It
SHALL accept a title and an optional body.

Publishing SHALL NOT push `main`, force-push, or deploy anything. Publishing
again for a workspace that already has a pull request SHALL push further commits
to the same branch and return the same pull-request URL. A repository adapter
without pull-request support SHALL report that publishing is unsupported. A
forge failure SHALL fail the operation and leave the workspace open with its
changes intact.

#### Scenario: Publish opens a pull request

- **WHEN** a client publishes a workspace with changes
- **THEN** a branch under `workbench/` exists on the remote
- **AND** a pull request from that branch to `main` exists
- **AND** the workspace stores the pull-request URL

#### Scenario: Publishing without changes is refused

- **WHEN** a client publishes a workspace whose tree matches its base commit
- **THEN** the operation returns an error naming the missing changes
- **AND** no branch or pull request is created

#### Scenario: Re-publishing updates the same pull request

- **WHEN** a client publishes, edits another file, and publishes again
- **THEN** the second push targets the same branch
- **AND** the same pull-request URL is returned
- **AND** no second pull request is created

#### Scenario: Main is never pushed

- **WHEN** a publish succeeds
- **THEN** the remote `main` branch is unchanged
- **AND** the returned URL points at a pull request, not a deployment

#### Scenario: Local repositories cannot publish

- **WHEN** a client publishes for a project using the local repository adapter
- **THEN** the operation returns an error saying pull requests are unsupported
- **AND** the checkout and its changes remain

### Requirement: Workspace access is authenticated

Workspace operations SHALL use the same authentication and session rules as the
rest of `/api` and the MCP surface. When authentication is enabled, an
unauthenticated request SHALL be rejected before any checkout or process is
started. No response or log line SHALL contain a forge token, model key, or
database URL.

#### Scenario: Anonymous workspace access is rejected

- **WHEN** authentication is enabled and an anonymous client opens a workspace
- **THEN** the response is `401`
- **AND** no checkout is created

#### Scenario: Credentials stay out of results

- **WHEN** a workspace, check, or publish result is read
- **THEN** it contains no configured secret
