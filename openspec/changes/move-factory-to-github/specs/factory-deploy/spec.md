# Spec Delta

## ADDED Requirements

### Requirement: CI runs on GitHub-hosted runners

The factory's CI SHALL run from `.github/workflows/` on GitHub-hosted runners,
SHALL NOT require a self-hosted runner, a private job image, or access to a
private network, and SHALL check out the event's commit with the standard
checkout action. Test jobs SHALL need no secrets.

#### Scenario: Pull request from a fork

- **WHEN** a pull request from a fork opens
- **THEN** the format, lint, Rust test, UI, and deploy script jobs run and can pass without secrets

### Requirement: Factory image on GHCR

The deploy job SHALL push the factory image to `ghcr.io/<owner>/<repo>` as
`:<commit-sha>` and `:latest`, authenticated with the workflow token, and the
registry scripts SHALL complete the Docker registry bearer-token challenge when
the registry demands one.

#### Scenario: Registry demands a bearer token

- **WHEN** the registry answers `401` with a `Bearer` challenge
- **THEN** the script fetches a token from the challenge realm and retries the request with it

### Requirement: One deploy at a time

Two factory deploys SHALL NOT run at once; a later deploy SHALL wait for the
running one instead of cancelling it.

#### Scenario: Two pushes land together

- **WHEN** a second push to `main` arrives while a deploy runs
- **THEN** its deploy waits for the first to finish

## MODIFIED Requirements

### Requirement: Deploy never skips silently

The CI deploy job SHALL fail, with an error naming each missing secret, when a
required deploy secret is empty, for `push` and `workflow_dispatch` alike.
`WORKBENCH_PUBLIC_URL` is required; registry credentials are not secrets and
come from the workflow token. After a successful deploy the job SHALL write a
`deploy/hive` commit status on the deployed SHA through the GitHub API, and
fail if the write fails. The deploy script suites SHALL run on every event in a
job the deploy job depends on. Two deploys SHALL NOT run at once.

#### Scenario: A push to main cannot deploy

- **WHEN** a required deploy secret is empty on a push to `main`
- **THEN** the deploy job fails and names the secret
