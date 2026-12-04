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
