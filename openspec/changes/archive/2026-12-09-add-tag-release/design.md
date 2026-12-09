# Design

## Trigger

A workflow runs from the commit a tag points at, so the commit must already
contain `release.yml`. `workflow_dispatch` with a `tag` input releases an
existing tag from `main`, which is how a tag on an older commit is released.

## Retag: curl, not `docker buildx imagetools create`

The script `GET`s `/v2/<repo>/manifests/<from>` and `PUT`s the same bytes to
`/v2/<repo>/manifests/<to>` with the manifest's own `Content-Type`. The digest
is the hash of those bytes, so both tags share one digest. That holds for a
single image manifest and for an index alike: an index's children are stored
by digest in the same repository and are not touched.

`imagetools create` re-assembles manifests and needs the docker CLI, the
runner socket and a credential file on disk. curl needs none of that, keeps
the token on its stdin like `registry-digest.sh`, and can be tested against a
mock registry. The script verifies the body hashes to `Docker-Content-Digest`
and that the `PUT` returns the same digest. A release tag never moves: an
existing `:vX.Y.Z` with another digest fails; with the same digest it succeeds
without writing.

## Notes

Range `<previous v* tag>..<tag>` (all history when there is none), merge
commits skipped. `!` and `BREAKING CHANGE:` footers go to Breaking changes
only; `feat`, `fix`, `perf`, `revert` have sections; non-conventional subjects
go to Other changes; `build`, `chore`, `ci`, `docs`, `refactor`, `style`,
`test` are counted in one line, not listed.

## Not checked by the workflow

That the commit is deployed and healthy is operator practice, documented in
`docs/releasing.md`. A `workflow_dispatch` re-release of an older tag runs
while a newer commit is deployed, so a health check would fail a correct run.

## Token

`secrets.GITHUB_TOKEN` creates the release. It has not been shown to be able
to; the fallback is a repository secret with `write:repository`.
