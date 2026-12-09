# Tasks

## 1. Server

- [x] 1.1 Reject a missing, empty, or blank `name` in `parse_project_body`
- [x] 1.2 Tests: missing, empty, and whitespace-only names answer `400` and
      leave the project list and the data directory unchanged
- [x] 1.3 OpenAPI `CreateProject` requires `name`

## 2. UI

- [x] 2.1 Disable `create` until the trimmed name is non-empty; primary button
- [x] 2.2 Show the derived slug and an inline rejection message
- [x] 2.3 `createProject()` never sends an empty name

## 3. Docs

- [x] 3.1 `docs/architecture.md` create-project row
