# Design

## Context

Skills are rows in the event store (`name`, `description`, `body`,
timestamps). The MCP handler (`crates/workbench-server/src/mcp.rs`) is one
`rmcp::ServerHandler` used by stdio and Streamable HTTP. `rmcp` 3.12.1
implements SEP-2640: the `skills/list`, `skills/get`, and
`resources/directory/read` handler methods,
`enable_skills_with_directory_read`, and the `Skill`, `SkillFrontmatter`,
`SkillResources`, and `SkillResource` model types. The server validates every
listed skill (`validate_skills`) before answering, so one invalid entry fails
the whole list. Its `SkillCatalog` serves a filesystem tree at runtime and does
not fit embedded or database-backed skills, so the handler builds entries
itself.

The console operator runs the shared `Toolset` and pauses every tool whose
registry entry is not `read_only` for human approval (`chat.rs`
`requires_approval`).

## Decisions

### Split by job, short entry files, references on demand

Each built-in skill covers one job, so a host loads only what the task needs.
`SKILL.md` stays under about 150 lines: when to use the skill, the steps, the
rules, and links to its references. The `workbench-factory` skill is the
router: the ground rules (use tools for state changes, never invent ids, never
claim a deployment without a tool result, read before create), the core loop
(`create_project` or find one, `submit_attempt`, `wait_for_attempt`, report the
URL), and when to load each other skill.

Content is written for the tools both agents have. Waiting uses
`wait_for_attempt`; MCP Tasks on `submit_attempt` are mentioned as an optional
alternative for hosts that support them.

### Built-ins are embedded with `include_dir`

The tree lives at `crates/workbench-core/skills/<name>/` and is embedded with
`include_dir` (added to `workbench-core`). `builtin_skills()` parses each
`SKILL.md` frontmatter once (lazily) and returns
`Skill { builtin: true, created_at: None, updated_at: None, files, .. }`.
`files` lists every relative path with size and SHA-256 digest.

Generated references are not checked in and are rendered once when the
catalog is built, so they cannot drift:

- `workbench-factory/references/tools.md` from `api::OPERATIONS` plus
  `wait_for_attempt` (name, title, description, grouped by area);
- `event-agents/references/agent-tools.md` from `AGENT_TOOLS`;
- `event-agents/references/placeholders.md` from `PLACEHOLDERS`.

Digests are stable for a given binary.

Alternative rejected: seed built-ins into the database. Seeding needs upgrade
logic when the text changes, and users could edit guidance that the next
release overwrites.

### `Factory` owns the merged catalog

- `list_skills`: built-ins first (`workbench-factory`, then the rest
  alphabetically), then stored skills newest first. Without an event store it
  returns the built-ins.
- `get_skill`: built-ins before the store.
- `create_skill`, `update_skill`, `delete_skill` with a built-in name return
  `409 Conflict` before the event store is touched, so the rule holds without
  Postgres.
- `create_agent`/`update_agent` with a built-in skill name return `400`;
  `ensure_skills_exist` and `load_run_input` keep reading the store only.
- `read_skill_file(name, path)` returns `{ path, media_type, text }`. Paths
  are validated with the workspace path rules (`workspaces::relative`):
  absolute or `..` is `400`; an unknown skill or file is `404`. A stored skill
  has only `SKILL.md`. The operation is `read_only`, so the console runs it
  without approval.

### Skill names

`validate_name` for skills also rejects consecutive hyphens, matching
SEP-2640. The rule already rejects leading and trailing hyphens and anything
but lowercase ASCII, digits, and hyphens, and caps length at 48.

### `SKILL.md` rendering

```
---
name: <name>
description: <description as a YAML double-quoted scalar>
---

<body>
```

The description is always double-quoted with JSON-style escapes (a valid YAML
double-quoted scalar), so `:`, quotes, and newlines round-trip. Built-in
`SKILL.md` files are checked in in this exact form; a test renders each
built-in and compares bytes. The output is deterministic, so a stored skill's
digest changes only when its name, description, or body changes.

### One URI scheme

Every skill is served at `skill://<name>/SKILL.md`; other files at
`skill://<name>/<path>`. Names need no percent-encoding. The manifest lists
every file with digest and size. `resources/directory/read` serves
`skill://<name>/` and its subdirectories, marking directories with
`inode/directory`. Media types: `.md` is `text/markdown`, anything else
`text/plain`. `skills/list` and `skills/get` carry `ttlMs` and
`cacheScope: private` (stored skills are per deployment and can change).

Integrity tests use rmcp's `Skill::validate` and live in
`workbench-server/tests`, because `workbench-core` does not depend on rmcp.

### Same advice on both surfaces

One function in `workbench-core` renders the guidance: the
`workbench-factory` body, then each other built-in skill's name and
description, then a line saying to load skills with `get_skill` /
`read_skill_file` or `skill://` URIs. The console prompt is that text plus the
selected-project sentence. MCP `instructions` are the same text. The router
body names `create_project`, `submit_attempt`, and `wait_for_attempt`, which
keeps the existing discovery scenario true. Each workflow prompt names the
skill for its workflow.

### `workbench://skills` resources are removed

`skill://` covers the same data in the standard shape. The `list_skills` and
`get_skill` tools stay for clients without the extension.

## Testing the content

- A tool mention is a backticked identifier that starts with a tool verb
  (`list_`, `get_`, `create_`, `update_`, `delete_`, `submit_`, `wait_`,
  `move_`, `start_`, `open_`, `close_`, `read_`, `write_`, `run_`,
  `publish_`, `post_`). Every mention in a built-in file must be a registry
  operation, `wait_for_attempt`, or an `AGENT_TOOLS` entry.
- Every relative Markdown link in a `SKILL.md` resolves to a file of that
  skill.
- The rendered guidance (router body plus index) is at most 8 KiB.

## Risks

- Guidance drift: covered by the content tests and generated references.
- Instruction size: hosts put `instructions` in every context; the 8 KiB cap
  bounds it.
