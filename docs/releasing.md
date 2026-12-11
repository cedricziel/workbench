# Releasing

Every push to `main` deploys and is named by its commit SHA. A **release** is a
milestone on top of that: a `vX.Y.Z` tag, a Forgejo release with notes, and a
`:vX.Y.Z` image tag that names the image already built for the tagged commit.

A tag is not a deploy gate. Pushing one never builds, pushes a new image, or
touches hive; the commit it names is already running (or was).

## When to tag

Tag a `main` commit only when it is **already deployed and healthy**. Before
you tag a commit `M`:

1. The `ci` run for `M` finished green, including the deploy job.
2. `GET /repos/cedricziel/workbench/commits/M/statuses` lists a successful
   `deploy/hive` status.
3. `<WORKBENCH_PUBLIC_URL>/api/health` reports `"commit": "M"` and the version
   you are about to release.

The release workflow does not check any of this. It cannot: re-releasing an
older tag with `workflow_dispatch` legitimately runs while a newer commit is
deployed. It does check what it can prove from the repository and the registry:
that the tag equals the workspace version, that the commit is on `main`, that
its release log entry exists, and that `:<sha>` exists.

## Verifying a deploy

`<WORKBENCH_PUBLIC_URL>/api/health` is the record of what runs: `commit` is the
deployed commit, `version` the workspace version, `built_at` the image build
time, `status` the app's own health.

A redeploy **restarts the app**: the whole surface answers `502` while the
container comes back. Measured between roughly 20 seconds and two minutes —
run 232 (2026-12-04) took about a minute. A `502` inside that window is the
restart, not a failed deploy: wait and re-probe. Never run a live check inside a
deploy window, and record the reading you did take in the release log entry.

## Version numbers

The version is `[workspace.package] version` in `Cargo.toml`. While it is
`0.x`:

- Bump **MINOR** (`0.1.0` to `0.2.0`) for a breaking change to the MCP or HTTP
  contract: a changed route, JSON shape, or tool schema.
- Bump **PATCH** for everything else.

Mark such commits with `!` (`feat(mcp)!: …`) or a `BREAKING CHANGE:` footer, so
they appear under Breaking changes in the notes. Do the same for a storage
layout change, because it limits rollback (below).

The bump is a normal pull request that edits `Cargo.toml` and nothing else
that matters. Merge it, let it deploy, then tag the merge commit. Builds
between releases report `X.Y.Z+<sha7>`; the release tag is the one that
matches `X.Y.Z` exactly.

## Cutting a release

```sh
git fetch origin
git tag -a vX.Y.Z -m "vX.Y.Z" <commit>
git push origin vX.Y.Z
```

The tag must be pushed from a commit that already contains
`.forgejo/workflows/release.yml`, because Forgejo runs the workflow file from
the tagged commit. For an older commit, run the `release` workflow by hand with
`workflow_dispatch` from `main` and pass the tag as the `tag` input.

The `release` workflow then:

1. Checks that the tag is `vX.Y.Z`, equals the workspace version at the tagged
   commit, that the commit is an ancestor of `origin/main`, and that the tag
   carries its release log entry (see "The release log").
2. Makes `:vX.Y.Z` name the same manifest as `:<tagged-sha>`, with no rebuild.
   It fails if `:<tagged-sha>` is missing, and it never moves a `:vX.Y.Z` that
   already names another digest.
3. Creates the Forgejo release for the tag with generated notes.

It needs only `REGISTRY_USER` and `REGISTRY_TOKEN` (`write:package`) and the
Actions token. It uses no hive or TrueNAS credentials.

The workflow is safe to re-run. If `:vX.Y.Z` already names the right digest, it
writes nothing; if the release already exists, it leaves it unchanged. To
correct a bad release, delete the release and the `:vX.Y.Z` registry tag by
hand, then re-run.

## Release notes

The body is built from the commits in `<previous v* tag>..<tag>`, with merge
commits skipped, because the commits they merge carry the subjects. If there is
no previous tag, the range is all history.

The first line is `Changes since vA.B.C.`, or, with no previous tag,
`First release: every change up to <sha7>.`

A tag may carry hand-written notes in `docs/releases/<tag>.md`. They are printed
after the first line, before the generated sections, which is how a breaking
migration is spelled out for users.

Each commit is one line, `- **scope:** subject (sha7)`, in these sections, in
this order, with empty sections left out:

| Section          | Commits                                                      |
| ---------------- | ------------------------------------------------------------ |
| Breaking changes | `type!:` subjects and commits with a `BREAKING CHANGE:` footer. These appear only here. |
| Features         | `feat`                                                       |
| Fixes            | `fix`                                                        |
| Performance      | `perf`                                                       |
| Reverts          | `revert`                                                     |
| Other changes    | subjects that are not conventional commits, and other types  |

`build`, `chore`, `ci`, `docs`, `refactor`, `style`, and `test` commits are not
listed. One closing line counts them: `N maintenance commits (…) are not
listed.`

The workflow adds a last line naming the image and its digest.

So the notes for `v0.1.0`, which has no previous tag, begin
`First release: every change up to <sha7>.`, list every feature and fix in
the history of the tagged commit, then give the maintenance count and the image
line. That is long once; later releases cover only the commits since the last
tag.

## The release log

`docs/releases/<tag>.md` is the release log: the one file a later reader opens
to see what a release changed and that the commit it names was verified live.

**It is required.** `scripts/release-check.sh` refuses a tag whose commit has no
`docs/releases/<tag>.md`, so a release cannot be cut from generated notes alone.
Write it in the bump pull request. Records start at `v0.3.0`; earlier tags
predate the convention and can still be re-released.

**Why it is required:** the generated sections can only carry a breaking change
whose own commit marks it (`feat(mcp)!: …` or a `BREAKING CHANGE:` footer). A
client-visible change nobody marked would otherwise reach the notes as nothing
at all and no step would fail. The hand-written file is where that change gets
named, and it is reviewed with the bump pull request.

**An entry contains:**

1. the client-visible changes — what changed, and what a client has to do about
   each — and the upgrade line;
2. a `## Live verification` section: the tagged commit, the `/api/health`
   reading (`commit`, `version`, `built_at`, `status`) and the image digest.

Section 2 is written as a follow-up commit on `main` after the tag, because the
tagged commit cannot record the verification of itself. The next release's
`release-check` refuses to run while the previous release's entry has no
`## Live verification` section, so the record cannot be forgotten.

The workflow prints the file between the intro and the generated sections, so
its content also reaches the published release body.

## Rollback

`:vX.Y.Z` is the same manifest as the commit's image. To go back to a release,
dispatch `ci` with `image_sha` set to the release commit:

```sh
git rev-parse vX.Y.Z^{commit}
```

The deploy job verifies the registry digest and that the public health URL
reports that commit. An image built before the build identity landed does not
report a commit, so rolling back to one fails that check.

Rollback is only safe when **no storage-layout change happened between the two
versions**. Workbench has no migrations: the schema is created at startup with
`CREATE TABLE IF NOT EXISTS`, so an older binary can misread or fail on a newer
layout. Startup now refuses stale or unversioned schemas before applying DDL;
if a layout change is in between, restore a snapshot taken before the upgrade,
or start from an empty database.
