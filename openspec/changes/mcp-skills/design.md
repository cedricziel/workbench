# Design

## Context

Skills are rows in the event store (`name`, `description`, `body`). The MCP
handler (`crates/workbench-server/src/mcp.rs`) is one `rmcp::ServerHandler`
used by stdio and Streamable HTTP. `rmcp` 3.12.1 implements SEP-2640: the
`skills/list`, `skills/get`, and `resources/directory/read` handler methods,
`enable_skills_with_directory_read`, and the `Skill`, `SkillFrontmatter`,
`SkillResources`, and `SkillResource` model types with validation. Its
`SkillCatalog` serves a filesystem tree at runtime and does not fit embedded or
database-backed skills, so the handler builds entries itself.

## Decisions

### Split by job, short entry files, references on demand

Each built-in skill covers one job an agent does with the factory, so a host
loads only what the task needs. `SKILL.md` stays under about 150 lines: when to
use the skill, the steps, the rules, and links to its references. References
hold detail that only some tasks need (limits, catalogs, contracts). The
`workbench-factory` skill is the router: it states the ground rules (use tools
for state changes, never invent ids, never claim a deployment without a tool
result, read before create) and names the other five skills with when to load
each.

Scripts ship only where a local helper is useful to a client and cannot be a
tool: `check-deployment.sh` (fetch a deployed URL and check status and entry
page) and `send-test-webhook.sh` (sign and post a test delivery with a known
secret). Both are POSIX shell, take every value as an argument, and print what
they send.

### Built-ins are embedded with `include_dir`

The tree lives at `crates/workbench-core/skills/<name>/` and is embedded with
`include_dir` (already a workspace dependency). A `builtin_skills()` function
parses each `SKILL.md` frontmatter once and returns
`Skill { builtin: true, files, .. }`, where `files` lists every relative path
with size and SHA-256 digest.

`references/tools.md` in `workbench-factory` is not checked in. It is rendered
from the operation registry (name, title, one-line description, grouped by
area) when the catalog is built, so the tool list cannot drift. Its digest is
stable for a given binary.

Alternative rejected: seed built-ins into the database. Seeding needs upgrade
logic when the text changes, and users could edit guidance that the next
release overwrites.

### `Factory` owns the merged catalog

`Factory::list_skills` returns built-ins first, then stored skills; `get_skill`
checks built-ins before the store. Create, update, and delete with a built-in
name return `409 Conflict`. Listing and reading built-ins works without an
event store. `read_skill_file(name, path)` returns `{ path, media_type, text }`
for a built-in file, or `SKILL.md` for a stored skill; any other path is
`404`. Paths use the same rules as workspace paths: relative, no `..`.

Stored skills keep one file. `files` for a stored skill lists only `SKILL.md`.

### One URI scheme

Every skill is served at `skill://<name>/SKILL.md`; other files at
`skill://<name>/<path>`. Names are lowercase ASCII, digits, and hyphens, so no
percent-encoding is needed. `SKILL.md` text is YAML frontmatter (`name`,
`description`) and the body; stored skills are rendered in that form on read.
The manifest lists every file with digest and size. `resources/directory/read`
serves `skill://<name>/` and its subdirectories, marking directories with
`inode/directory`.

Media types: `.md` is `text/markdown`, `.sh` is `text/x-shellscript`, anything
else `text/plain`. All built-in files are UTF-8 text.

### Same advice on both surfaces

The console operator's system prompt is the `workbench-factory` body, the
index of the other skills (name, description), and the selected-project
sentence. The operator loads the rest with `get_skill` and `read_skill_file`,
which it already has through the shared toolset. MCP `instructions` say to
read `skill://workbench-factory/SKILL.md` (or call `get_skill`) first. The
existing prompts name the skill to load for their workflow.

### `workbench://skills` resources are removed

`skill://` covers the same data in the standard shape. The `list_skills` and
`get_skill` tools stay for clients without the extension.

## Risks

- Guidance drift. Tests assert that every tool name mentioned in any built-in
  file exists in the registry, that every relative link in a `SKILL.md`
  resolves to an embedded file, and that every built-in passes rmcp's
  `Skill::validate`.
- Context cost. Short entry files and on-demand references keep the always-on
  part (the router body in the console prompt) small; a test caps it at 8 KiB.
