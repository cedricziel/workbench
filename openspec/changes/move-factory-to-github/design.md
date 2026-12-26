# Design

## Runners

Every job runs directly on GitHub-hosted `ubuntu-latest`. Those runners ship
Docker, so the Rust tests that publish container ports reach them on
`127.0.0.1` without `--network host`. The Rust job installs the stable
toolchain with `rustfmt` and `clippy` and uses a Rust build cache. The UI job
uses `actions/setup-node` with Node 22 and Corepack for pnpm. Pull requests from
forks run the test jobs without secrets; nothing in them needs one.

## Registry

The image is `ghcr.io/cedricziel/workbench:<sha>` and `:latest`. The deploy job
logs in with `GITHUB_TOKEN` (`packages: write`); the release job needs the same
permission to retag. The package is public, so hive pulls it without
credentials and the deploy script needs no registry secret.

GHCR rejects basic auth on `/v2/` manifest requests. Both registry scripts
therefore handle a `401` with a `WWW-Authenticate: Bearer realm=...,service=...`
challenge: they request a token from the realm for
`repository:<repo>:pull` (digest) or `pull,push` (retag) with the basic
credentials, then retry with `Authorization: Bearer <token>`. A registry that
accepts basic auth directly keeps working, and the existing mock-API tests gain
a challenge case. Credentials stay on curl's stdin.

`REGISTRY_USER` becomes `github.actor` and `REGISTRY_TOKEN` the job's
`GITHUB_TOKEN`, passed through the environment, so the scripts' interface does
not change.

## Deploy

The deploy job keeps its shape: secret check, select image, build or verify
rollback, deploy to hive, record status. Changes:

- `REGISTRY=ghcr.io`, image repository `github.repository` (lowercase).
- `permissions: contents: read, packages: write, statuses: write`.
- `concurrency: deploy-hive` without cancelling, so two pushes never deploy at
  once.
- The status write targets `${GITHUB_API_URL}/repos/<repo>/statuses/<sha>`; the
  LAN fallback goes.
- The required-secret list drops `REGISTRY_USER` and `REGISTRY_TOKEN`.

hive's control plane at `https://hive-mcp.58lab.org/mcp` is reachable from the
internet, so GitHub-hosted runners can deploy.

## Release

`release.yml` keeps the tag check, ancestry check, retag, and notes. The final
step creates the release with `gh release create <tag> --notes-file <notes>
--verify-tag` unless `gh release view <tag>` already finds one, which keeps
re-runs idempotent and leaves an existing release unchanged.

## Cutover

1. Merge the workflow PRs on GitHub; set the deploy secrets in GitHub first so
   the first `main` push deploys.
2. Stop merging on Forgejo, push any commits Forgejo merged since the initial
   import, and confirm a green GitHub deploy.
3. Archive the Forgejo repository and set `origin` to GitHub in local clones.

Open Forgejo pull requests are not migrated; their authors re-open them on
GitHub.

## Risks

- A GHCR package created by the first push is private by default; it has to be
  made public once, or hive's pull fails. The deploy's digest proof catches
  this.
- Shared runners are slower than the LAN runner for `cargo test`; the build
  cache limits the cost.
