# Tasks

## 1. Config and derivation

- [x] 1.1 Parse `WORKBENCH_FORGEJO_PUBLIC_HOST` like the other host values and
      keep it on `ForgejoConfig`; cover set, unset, trimming, and rejection of a
      non-http(s) value
- [x] 1.2 `PublicView` in core: repository reference, host-free name, project
      copy, free-text and JSON redaction; unit-test public host set and unset,
      `file://` untouched, and that the internal host is never emitted

## 2. Boundaries

- [x] 2.1 Attempt log writer uses the host-free repository name
- [x] 2.2 HTTP project responses, JSON response redaction, and event frames
- [x] 2.3 MCP tool results, task results, and resources
- [x] 2.4 Forgejo `validate_attached` accepts the public host and stores the
      internal form
- [x] 2.5 HTTP, MCP, and event tests assert the internal host and port never
      appear, including in rows written before the change

## 3. Console

- [x] 3.1 `RepositoryLink` used by the project sidebar and the chat page, with a
      link-versus-text test

## 4. Deploy and docs

- [x] 4.1 `deploy-truenas.sh`, compose template, and CI pass the optional value
- [x] 4.2 `README.md`, `docs/deployment.md`, and `docs/architecture.md`
