# Proposal

## Why

Every push to `main` deploys, so the only name for a build is its commit SHA.
Nothing marks a milestone: there are no tags, no releases, and no stable image
tag to point at or roll back to by version.

## What Changes

- **Release workflow.** A new `.forgejo/workflows/release.yml` reacts to a
  pushed `v*` tag (and to `workflow_dispatch` with a `tag` input, so a release
  can be re-run). It checks the tag against the workspace version and against
  `main`, retags the image already built for the tagged commit as `:vX.Y.Z`
  with no rebuild, and creates the Forgejo release with notes generated from
  conventional commits.
- **No deploy on tag.** The workflow never builds, never pushes a new image,
  and never touches hive. It needs only the registry secrets.
- **Four scripts, each with a test:** `release-check.sh`, `registry-retag.sh`,
  `release-notes.sh`, `forgejo-release.sh`. The `deploy-scripts` CI job runs
  them on every event.
- **Policy.** `docs/releasing.md` states when to tag, the 0.x versioning rule,
  the notes format, and rollback.

No backwards compatibility concerns: nothing existing changes.

## Impact

- Specs: new `factory-release`.
- Code: `.forgejo/workflows/release.yml`, `.forgejo/workflows/ci.yml`
  (`deploy-scripts` only), `scripts/`, docs.
