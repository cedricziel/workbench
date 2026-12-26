# Proposal

## Why

The workbench repository now lives publicly at `github.com/cedricziel/workbench`
with its full history and tags. Its CI, image registry, releases, and hive
self-deploy still run on the Forgejo instance at `code.58lab.org` and depend on
the LAN: the test job clones from `192.168.178.6:30142` and runs in a private CI
image. Forgejo stops being the factory's home, so every factory path has to run
on GitHub, on GitHub-hosted shared runners, with no LAN access.

## What Changes

- Replace `.forgejo/workflows/` with `.github/workflows/ci.yml` and
  `release.yml` running on GitHub-hosted `ubuntu-latest` runners without job
  containers or self-hosted runners.
- Test with `actions/checkout` and a stock Rust toolchain plus `rustfmt` and
  `clippy`; drop the LAN checkout workaround and the private
  `rust-ci` image.
- **BREAKING**: Publish the factory image to `ghcr.io/cedricziel/workbench`
  (public package) and authenticate with the workflow's `GITHUB_TOKEN`. Images
  built on Forgejo are not migrated; rollback reaches only SHAs built on GitHub.
- Teach the registry scripts the Docker registry token handshake so they work
  against GHCR.
- Record the `deploy/hive` status through the GitHub commit-status API.
- **BREAKING**: Create releases with the GitHub Releases API; remove
  `scripts/forgejo-release.sh` and its test.
- Update docs, `AGENTS.md`, and `README.md` to describe GitHub as the factory's
  forge, then retire the Forgejo repository (archive it) and point local remotes
  at GitHub.

## Non-goals

- The `Repository`, registry, and webhook adapters that serve generated apps
  keep their Forgejo support. Deploying generated apps and deploying the
  factory stay separate paths.
- No GitHub Actions caching beyond a Rust build cache; no Dependabot or
  release automation changes.

## Capabilities

### Modified Capabilities

- `factory-deploy`: CI runs on GitHub-hosted runners, pushes to GHCR, and
  records the deploy status on GitHub.
- `factory-release`: Releases are GitHub releases and retag the GHCR image.

## Impact

- **CI**: `.forgejo/` removed, `.github/workflows/` added; `docker/rust-ci.Dockerfile` removed.
- **Scripts**: `registry-digest.sh`, `registry-retag.sh`, and their tests gain
  token auth; `forgejo-release.sh` and `test_forgejo_release.py` removed.
- **Secrets**: `REGISTRY_USER` and `REGISTRY_TOKEN` disappear. The remaining
  deploy secrets and the `WORKBENCH_FORGEJO_PUBLIC_HOST` variable must be set
  by hand in the GitHub repository; their values cannot be exported from Forgejo.
- **Hive**: pulls the public GHCR image without registry credentials.
