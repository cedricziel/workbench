# Design

## Identity mechanism

`option_env!("GIT_SHA")` and `option_env!("BUILD_TIME")` in
`workbench-server/src/build_info.rs`, no `build.rs`. `.dockerignore` excludes
`.git`, so a build script could not run git inside Docker, and a timestamp read
inside a build script would force a rebuild every time. rustc records the
variables it reads, so Cargo rebuilds the crate when they change.

| Build                            | commit    | built_at  | version string |
| -------------------------------- | --------- | --------- | -------------- |
| local `cargo build`/`cargo test` | `unknown` | `unknown` | `0.1.0`        |
| `docker build .` without args    | `unknown` | `unknown` | `0.1.0`        |
| CI image                         | 40-hex    | ISO 8601  | `0.1.0+f08fb41` |

An empty value counts as `unknown`. `BuildInfo` is a plain value with
`display_version()`, `etag()`, and `health(counts)`, so web and MCP share one
body and tests can compare two commits.

## Dockerfile

`ARG GIT_SHA`/`BUILD_TIME` (default `unknown`) in the build stage, passed to
`cargo build`. The runtime stage redeclares `GIT_SHA` and `VERSION` only for the
`LABEL`s; nothing reads them at runtime. CI passes `VERSION` from the workspace
`Cargo.toml` because the Dockerfile cannot see it, and checks the built image's
revision label before pushing.

## Deploy script order

validate inputs → previous image → create/update → wait RUNNING →
`verify_release` (digest, RAK-5) → `health_check` (commit) → summary.
The digest check is quick and names the hive-side cause, so it runs first.
`EXPECTED_COMMIT` requires `WORKBENCH_PUBLIC_URL`; without `EXPECTED_COMMIT`
the health check still accepts HTTP 200 (local deploys).

## CI

`Check deploy secrets` exits 1 listing the missing names; there is no `ready`
output. After a successful deploy, a curl `POST .../statuses/<sha>` with context
`deploy/hive` records the deploy, using `GITHUB_API_URL` or the internal
Forgejo address the checkout steps use. A failed write fails the step.
`deploy-tests` runs both python suites on every event and the deploy job
`needs` it.
