# Tasks

## 1. Attempt branch

- [x] 1.1 `attempt_refspec` refusing refs outside `refs/heads/attempt/`; tests
- [x] 1.2 `commit_and_push` pushes `HEAD:refs/heads/attempt/<id>`
- [x] 1.3 Adapter tests: attempt branch present, default branch untouched
- [x] 1.4 Attempt log names the branch

## 2. Default branch from provisioning

- [x] 2.1 `DEFAULT_BRANCH` constant; pull request base and workspace base
      fallback use it
- [x] 2.2 Forgejo create body: `auto_init` and `default_branch`
- [x] 2.3 Local provisioning: empty-tree commit on `main`
- [x] 2.4 Tests: main present and unmoved, clone succeeds, workspace checkout
      and pull request against `main` after attempts only
- [x] 2.5 Verify skill asserts main exists and is unmoved

## 3. Attachment guard

- [x] 3.1 `WORKBENCH_FACTORY_REPOSITORY` in `Config`, normalised
- [x] 3.2 `ForgejoRepository::validate_attached` refusal and tests
- [x] 3.3 CI export, deploy script forward, deploy script test
- [x] 3.4 Docs
