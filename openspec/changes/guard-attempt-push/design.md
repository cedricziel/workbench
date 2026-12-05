# Design

## One place builds the push target

`git::attempt_refspec` takes a full ref and returns `HEAD:<ref>` only when the
ref is under `refs/heads/attempt/` with a non-empty, well-formed remainder. It
rejects `main`, `master`, `trunk`, tags, `..`, `:` and whitespace. This is a
positive check on the namespace, not a deny-list of branch names, so a default
branch with any name is equally safe. `commit_and_push` builds the ref from
`workbench_core::attempt_branch(id)`, which the attempt log also uses. Nothing
is forced.

`publish_branch` (code workspaces) keeps its own `main`/`master` refusal.

## The default branch exists from provisioning

Pushing attempts to a branch means nothing writes the default branch any more,
so a managed repository would have none, while pull requests
(`factory.rs`) and workspace bases (`workspace.rs`) name `main`. Forgejo's API
cannot settle this: it reports `default_branch: "main"` with `empty: true` for a
repository with no branches, so resolving the default branch would still point
at a ref that does not exist. Provisioning therefore creates the branch.

- `workbench_core::DEFAULT_BRANCH` (`"main"`) is the one name, used by
  provisioning, the pull request base, and the workspace base fallback.
- Forgejo: the create body sends `auto_init: true` and
  `default_branch: DEFAULT_BRANCH`. The initial commit holds a `README.md`; the
  template agent overwrites its own `README.md`, and the builder copies the
  worktree, so the served artifact is the same.
- Local: `init --bare --initial-branch=main`, then `commit-tree` over the empty
  tree and `update-ref refs/heads/main`. No files, so a fresh clone checks out
  an empty worktree exactly as before.
- Attached repositories are not touched; they already have a default branch, and
  an empty one still falls back to `checkout -b main` in `clone_into`.

## Attachment guard

`normalize_repository_ref` strips the scheme, host and credentials, any query
or fragment, trailing slashes and a trailing `.git`, then lowercases. The
configured value and the candidate URL go through the same function, so
`owner/repo` and `https://host/Owner/Repo.git/` compare equal. A configured
value that does not reduce to exactly `owner/repo` fails startup, because a
guard that can never match would pass silently.

The host is deliberately ignored: the factory repository lives on GitHub or
the CI forge while attached repositories live on the configured Forgejo host,
so a host comparison would never match. A same-named repository on the forge
is also refused.

Only `ForgejoRepository` enforces it. The local adapter attaches by file path
and has no owner/repo to compare.
