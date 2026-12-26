# Tasks

Each group is one reviewable PR under 500 changed lines. Merge in order.

## 1. Registry token auth (PR 1)

- [x] 1.1 Add a failing mock-API test for a `401` Bearer challenge to `test_registry_digest.py` and `test_registry_retag.py`; verify they fail on the current scripts.
- [x] 1.2 Implement the challenge handshake in `registry-digest.sh` and `registry-retag.sh` with credentials on stdin; verify all script tests pass and basic-auth registries still work.

## 2. GitHub Actions CI and deploy (PR 2)

- [ ] 2.1 Add `.github/workflows/ci.yml` with test, UI, and deploy-script jobs on `ubuntu-latest`; verify a pull request run is green.
- [ ] 2.2 Port the deploy job to GHCR with `GITHUB_TOKEN`, `concurrency: deploy-hive`, and the GitHub status write; verify `actionlint` passes.
- [ ] 2.3 Remove `.forgejo/workflows/ci.yml` and `docker/rust-ci.Dockerfile`.

## 3. GitHub releases (PR 3)

- [ ] 3.1 Add `.github/workflows/release.yml` that retags on GHCR and creates the release with `gh`, skipping an existing one; verify `actionlint` passes.
- [ ] 3.2 Remove `.forgejo/`, `scripts/forgejo-release.sh`, and `scripts/test_forgejo_release.py`; update `AGENTS.md` commands.

## 4. Docs (PR 4)

- [ ] 4.1 Rewrite the factory parts of `docs/deployment.md`, `docs/releasing.md`, and `README.md` for GitHub, GHCR, and the GitHub secret list; verify every named secret matches the workflows.

## 5. Cutover (manual)

- [ ] 5.1 Set the deploy secrets and the `WORKBENCH_FORGEJO_PUBLIC_HOST` variable in the GitHub repository.
- [ ] 5.2 After the first GHCR push, make the `workbench` package public; verify a `main` deploy reports `deploy/hive` success.
- [ ] 5.3 Push commits merged on Forgejo since the import, archive the Forgejo repository, and point local `origin` remotes at GitHub.
