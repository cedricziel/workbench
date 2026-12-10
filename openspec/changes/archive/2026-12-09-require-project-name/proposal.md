# Proposal

## Why

`POST /api/projects` accepts a body without a usable name. An empty body, an
empty string, or whitespace creates a project with the default slug `project`
and provisions a repository for it. The create form in the UI sends exactly
that. Nothing tells the user, and the repository outlives the project (RAK-32).

## What Changes

- **HTTP create requires a name.** `name` is required, must be a string, and
  must contain a non-whitespace character. Otherwise the endpoint answers
  `400` with the existing `{"error": "..."}` body before the factory is called,
  so no project row, repository, or data directory is created. This applies to
  managed and attached (`repository_url`) projects alike.
- **UI.** `create` is disabled until the trimmed name is non-empty, shows the
  derived slug under the input, and shows a rejected create inline.
- **OpenAPI.** `CreateProject` marks `name` required with `minLength: 1`.
- **MCP unchanged.** `create_project` keeps its optional `name`; closing that
  gap is a separate decision.

**BREAKING:** `POST /api/projects` without a name stops returning `201`. No
compatibility path, per the repository rules.

## Impact

- Specs: `projects` (modified requirement "Project creation endpoint").
- Code: `crates/workbench-server/src/web.rs`, `crates/workbench-core/src/api.rs`
  (OpenAPI schema), `ui/src/ProjectSidebar.tsx`, `ui/src/projects.ts`,
  `ui/src/App.tsx`, `ui/src/styles.css`, docs.
