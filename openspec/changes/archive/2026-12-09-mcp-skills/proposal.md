# Proposal

## Why

An agent that connects to the factory over MCP gets about 50 tools and a
one-line `instructions` string. It does not learn how to work with the factory:
when to use the board versus a direct attempt, how to wait for a build, how to
read a failure, how to change real code, or how to wire an event agent. The
console operator in the UI has a longer hand-written system prompt, so the two
surfaces give agents different advice, and neither can load more detail on
demand.

Stored skills already exist (`/api/skills`, the `*_skill` tools, and
`workbench://skills`), but MCP hosts cannot discover them as skills. The
Skills extension (`io.modelcontextprotocol/skills`, SEP-2640) is implemented by
`rmcp` 3.12.1, which the server already uses.

## What Changes

- **Built-in factory skills.** Ship six read-only skills with the binary, one
  per job an agent does with the factory. Each is a directory: a short
  `SKILL.md` plus `references/` loaded on demand. No scripts: every action has
  a tool, and a local script would need credentials or URLs the client does
  not have.

  | Skill                 | Job                                                          | References                                         |
  | --------------------- | ------------------------------------------------------------ | -------------------------------------------------- |
  | `workbench-factory`   | Entry point: mental model, ground rules, which skill to load | `concepts.md`, `tools.md` (generated)              |
  | `shipping-attempts`   | Submit an attempt, wait for it, verify the deployment        | `app-contract.md`, `writing-prompts.md`            |
  | `working-the-board`   | Cards, stages, auto-start, retries, success routing, triage  | `stage-routing.md`                                 |
  | `changing-code`       | Code workspaces: open, edit, check, diff, publish a PR       | `workspace-limits.md`, `publish-checklist.md`      |
  | `diagnosing-failures` | Read a failed attempt, decide retry versus fix               | `failure-catalog.md`                               |
  | `event-agents`        | Skills, agents, triggers, deliveries, runs                   | `placeholders.md`, `agent-tools.md` (generated)    |

  The factory lists built-ins with stored skills, so HTTP and MCP share one
  catalog. Creating, updating, or deleting a skill with a built-in name is
  rejected, and event agents cannot reference built-in skills (they run with
  repository tools and cannot read references).
- **Read skill files everywhere.** A new read-only registry operation
  `read_skill_file` (`GET /api/skills/{name}/file?path=…`, MCP tool) returns
  one file of a skill, so the console operator and clients without the
  extension can load references.
- **Skills over MCP.** Declare the Skills extension with directory reads.
  `skills/list` and `skills/get` return every skill at
  `skill://<name>/SKILL.md` with a digest manifest of all its files;
  `resources/read` and `resources/directory/read` serve the files.
- **Same advice on both surfaces.** The console operator's system prompt and
  the MCP `instructions` both carry the `workbench-factory` body and the index
  of the other skills. Both agents load the rest with the same tools.
- **Skill names follow SEP-2640.** Skill names may no longer contain `--`.
- **BREAKING:** remove the `workbench://skills` root and the
  `workbench://skills/{name}` template; `skill://` replaces them. Skill JSON
  gains `builtin` and `files`; built-in skills have `null` timestamps.

## Capabilities

### New Capabilities

- `factory-skills`: built-in, read-only skills shipped with the factory, the
  skill file operation, skill naming, and their use as shared guidance.

### Modified Capabilities

- `mcp-surface`: Skills extension, `skill://` resources and directory reads,
  instructions from the built-in skill, the `read_skill_file` tool in the
  inventory, and removal of the `workbench://skills` resources.

## Dependencies

- `add-webhook-agents` (unarchived) owns the event-agents "Skill definitions"
  requirement. This change narrows it (name rule, reserved names, no built-ins
  on agents) through `factory-skills`; archive `add-webhook-agents` first.
- `add-code-change-workspaces` also modifies "Project-first tool inventory".
  Whichever change archives second rebases its copy of that requirement.

## Impact

- `workbench-core`: embedded skill tree, `Skill.builtin`/`files`, factory merge
  and name reservation, `read_skill_file` operation, generated references.
- `workbench-server`: HTTP route, MCP handler, console system prompt.
- Docs: `docs/architecture.md` (resources, skill routes),
  `docs/mcp-protocol-assessment.md` (P9), README MCP section, verify skill.
- No storage change: built-ins are not persisted; stored skills stay single-file.

## Non-goals

- Editing skills in the UI.
- Multi-file stored skills.
- Skill scripts.
- Built-in skills on event agents.
- Replacing the existing prompts; they stay as slash-command entry points and
  name the skill to load.
