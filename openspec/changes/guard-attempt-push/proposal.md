# Proposal

## Why

An attempt on a project whose repository was attached to workbench's own
repository committed and pushed straight onto the factory's `main`, replacing
`README.md` and adding `app.json` and `index.html`. The cause is that every
attempt pushed `HEAD:refs/heads/main`, so an attached repository's default
branch was overwritten by generated files, and nothing stopped a project from
attaching the repository it is built from.

## What Changes

- **Attempts push a branch.** An attempt commits on top of the repository's
  default branch and pushes `attempt/<id>`. No attempt writes a default branch,
  whatever it is called. The push target is built in one place that refuses any
  ref outside `refs/heads/attempt/`. Integration is a human or merge step.
- **The factory repository is never attached.** New optional
  `WORKBENCH_FACTORY_REPOSITORY` (`owner/repo` or URL). When set, attaching a
  repository that normalises to it is refused. CI sets it to the workflow's
  repository and the deploy script forwards it. Unset refuses nothing.
- The attempt log names the branch it pushed to.

No backwards compatibility: a repository that previously accumulated attempts
on its default branch now accumulates `attempt/<id>` branches, and an empty
repository keeps no default branch until someone merges one.

## Impact

- Specs: `project-repositories`.
- Code: `workbench-adapters` (`git`, `forgejo`), `workbench-core` (`config`,
  `domain`, `factory` log line), `workbench-server` wiring,
  `.forgejo/workflows/ci.yml`, `scripts/deploy-truenas.sh`.
- Deploy semantics are unchanged: the deployer serves the local artifact.
