# Design

## Context

Skills are rows in the event store (`name`, `description`, `body`). The MCP
handler (`crates/workbench-server/src/mcp.rs`) is one `rmcp::ServerHandler`
used by stdio and Streamable HTTP. `rmcp` 3.12.1 implements SEP-2640: the
`skills/list` and `skills/get` handler methods, `ServerCapabilities::enable_skills`,
and the `Skill`, `SkillFrontmatter`, `SkillResources`, and `SkillResource`
model types with validation. Its `SkillCatalog` serves a filesystem tree and
does not fit database-backed skills, so the handler builds entries itself.

## Decisions

### Built-ins live in `workbench-core` and are merged by `Factory`

`crates/workbench-core/skills/workbench-factory/SKILL.md` is embedded with
`include_str!`. A `builtin_skills()` function parses the frontmatter once and
returns `Skill { builtin: true, .. }`. `Factory::list_skills` returns built-ins
first, then stored skills; `get_skill` checks built-ins before the store.
Create, update, and delete with a built-in name return `409 Conflict`.

Built-ins work without the event store, so `list_skills` and `get_skill` no
longer fail when Postgres is not configured; they return built-ins only.

Alternative rejected: seed built-ins into the database. Seeding needs upgrade
logic when the text changes, and users could edit factory guidance that the
next release overwrites.

### One URI scheme, one file per skill

Every skill is served at `skill://<name>/SKILL.md`. Names are already
restricted to lowercase ASCII, digits, and hyphens, which satisfies SEP-2640
without percent-encoding. The file text is

```
---
name: <name>
description: <description>
---

<body>
```

Built-in files are stored in this exact form; stored skills are rendered on
read. The manifest lists one `SkillResource` with the SHA-256 digest and size
of those bytes, so hosts can verify integrity. `resources/read` serves the
same bytes as `text/markdown`.

Directory reads are not declared; every skill is a single file.

### Guidance has one source

The console operator's system prompt is the built-in skill body plus the
existing project-selection sentence. MCP `instructions` becomes a short pointer:
read `skill://workbench-factory/SKILL.md` (or call `get_skill`) before working.
The body is the long form; instructions stay short because hosts put them in
every context.

### `workbench://skills` resources are removed

`skill://` covers the same data with the standard shape. Keeping both would
list every skill twice. The `list_skills`/`get_skill` tools stay for clients
without the extension.

## Risks

- Guidance drift: the skill text can go stale against the tool surface. A test
  asserts that every tool name the skill mentions exists in the registry.
- Name collisions with existing stored skills: none in practice, and the
  no-backwards-compatibility rule means a fresh database is the upgrade path.
