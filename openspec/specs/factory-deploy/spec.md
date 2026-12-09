# factory-deploy Specification

## Purpose

TBD - created by archiving change add-build-identity. Update Purpose after archive.

## Requirements

### Requirement: Image build identity

The factory image SHALL be built with the `GIT_SHA` and `BUILD_TIME` build
arguments, each defaulting to `unknown`, and SHALL carry the OCI labels
`org.opencontainers.image.revision` (the commit) and
`org.opencontainers.image.version` (the crate version). CI SHALL check the
built image's revision label against the commit before pushing it.

#### Scenario: A build without arguments still works

- **WHEN** the image is built without `GIT_SHA` and `BUILD_TIME`
- **THEN** the build succeeds and the binary reports `unknown`

### Requirement: Deploy proves the running commit

When `EXPECTED_COMMIT` is set, the deploy script SHALL require
`WORKBENCH_PUBLIC_URL` and SHALL fail unless `<url>/api/health` reports a
`commit` equal to `EXPECTED_COMMIT` before `DEPLOY_TIMEOUT` seconds pass. It
SHALL poll, treating another commit as the previous container still answering.
It SHALL run after the digest verification and SHALL name the last observed
state and the previous image when it fails. Without `EXPECTED_COMMIT` the check
SHALL accept HTTP 200.

#### Scenario: The new commit appears

- **WHEN** health reports the old commit and then the expected commit
- **THEN** the deploy succeeds and records the commit in the job summary

#### Scenario: The wrong commit keeps answering

- **WHEN** health reports another commit until the timeout
- **THEN** the deploy fails naming the observed and expected commits

### Requirement: Deploy never skips silently

The CI deploy job SHALL fail, with an error naming each missing secret, when a
required deploy secret is empty, for `push` and `workflow_dispatch` alike.
`WORKBENCH_PUBLIC_URL` is required. After a successful deploy the job SHALL
write a `deploy/hive` commit status on the deployed SHA, and fail if the write
fails. The deploy script suites SHALL run on every event in a job the deploy job
depends on.

#### Scenario: A push to main cannot deploy

- **WHEN** a required deploy secret is empty on a push to `main`
- **THEN** the deploy job fails and names the secret
