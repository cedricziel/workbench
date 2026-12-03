# Proposal

## Why

Nothing in a running factory says which build it is. `/api/health` reports
only counts, the MCP server and Server Card report the constant crate version,
and the Server Card ETag is that constant too, so an MCP client that cached the
card never sees a new build. The deploy script accepts any HTTP 200 from the
public health URL, so a deploy can be green while an old container still
answers. And the deploy job skips build and deploy with only a `::notice::`
when a secret is missing, so a push to `main` can be fully green while nothing
shipped (runs 743, 699, 525, 512, 476, 474).

## What Changes

- **Build identity.** The binary compiles in the commit and build time from the
  `GIT_SHA` and `BUILD_TIME` build arguments (`unknown` when absent).
  `GET /api/health` and `get_health` add `version`, `commit`, and `built_at`.
  MCP `server_info` and the Server Card report `<crate version>+<sha7>`, and
  the public JSON ETag is that same string, so it changes with every build.
  The image carries `org.opencontainers.image.revision` and `.version` labels.
- **Verified deploy.** The deploy script takes `EXPECTED_COMMIT` and fails
  unless `<WORKBENCH_PUBLIC_URL>/api/health` reports that commit before the
  timeout. It runs after the digest check of the previous change.
- **No silent skip.** A missing deploy secret fails the deploy job, for
  `push` and `workflow_dispatch` alike. `WORKBENCH_PUBLIC_URL` becomes
  required. A successful deploy writes a `deploy/hive` commit status on the
  deployed SHA, so "was SHA X deployed" is queryable.
- **Deploy tests on every event.** The deploy script suites run in their own
  job on pull requests too, and gate the deploy job.

No backwards compatibility: an image built before this change has no `commit`
field, so rolling back to one fails the commit check after it is running.

## Impact

- Specs: `mcp-surface` (health, Server Card), new `factory-deploy`.
- Code: `workbench-server` (`build_info`, `web`, `mcp`), `workbench-core`
  (`Health` schema), `Dockerfile`, `.forgejo/workflows/ci.yml`,
  `scripts/deploy-truenas.sh`.
