# Spec Delta

## MODIFIED Requirements

### Requirement: Release notes from conventional commits

The workflow SHALL create the GitHub release for the tag with notes built
from the conventional commit subjects since the previous `v*` tag, or from the
first commit when there is none. It SHALL leave an existing release unchanged.

#### Scenario: First release

- **WHEN** no earlier `v*` tag exists
- **THEN** the notes begin "First release" and cover all history

#### Scenario: Re-run

- **WHEN** the release for the tag already exists
- **THEN** the run succeeds and the release is not modified

### Requirement: No deploy on tag

The release workflow SHALL NOT build or push a new image, SHALL NOT use hive or
TrueNAS credentials, and SHALL NOT deploy. Its only registry write SHALL be the
`:vX.Y.Z` tag on GHCR, authenticated with the workflow token.

#### Scenario: Tag pushed

- **WHEN** a tag is pushed
- **THEN** no deploy runs and hive keeps running the same image
