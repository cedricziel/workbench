# factory-release Specification

## Purpose

TBD - created by archiving change add-tag-release. Update Purpose after archive.

## Requirements

### Requirement: Tag matches the workspace version

The release workflow SHALL fail unless the tag is `vX.Y.Z` and equals
`[workspace.package] version` in `Cargo.toml` at the tagged commit.

#### Scenario: Mismatch

- **WHEN** tag `v0.2.0` points at a commit whose workspace version is `0.1.0`
- **THEN** the release fails naming both versions and creates nothing

### Requirement: Only merged commits release

The workflow SHALL fail unless the tagged commit is an ancestor of
`origin/main`.

#### Scenario: Unmerged branch

- **WHEN** a tag points at a commit on a branch that is not merged to `main`
- **THEN** the release fails and creates neither an image tag nor a release

### Requirement: The release image is the built image

The workflow SHALL make `:vX.Y.Z` name the same manifest as `:<tagged-sha>`
without a rebuild, by storing that manifest's bytes under its own media type.
It SHALL fail if `:<tagged-sha>` does not exist, and SHALL fail rather than
move a `:vX.Y.Z` that already names another digest.

#### Scenario: Image index

- **WHEN** `:<tagged-sha>` is an image index
- **THEN** `:vX.Y.Z` is the same index with the same digest

#### Scenario: Missing image

- **WHEN** `:<tagged-sha>` is absent from the registry
- **THEN** the release fails and writes nothing

### Requirement: Release notes from conventional commits

The workflow SHALL create the Forgejo release for the tag with notes built
from the conventional commit subjects since the previous `v*` tag, or from the
first commit when there is none. It SHALL leave an existing release unchanged.

#### Scenario: First release

- **WHEN** no earlier `v*` tag exists
- **THEN** the notes begin "First release" and cover all history

#### Scenario: Re-run

- **WHEN** the release for the tag already exists
- **THEN** the run succeeds and the release is not modified

### Requirement: No deploy on tag

The release workflow SHALL NOT build or push an image, SHALL NOT use hive or
TrueNAS credentials, and SHALL NOT deploy.

#### Scenario: Tag pushed

- **WHEN** a tag is pushed
- **THEN** no deploy runs and hive keeps running the same image
