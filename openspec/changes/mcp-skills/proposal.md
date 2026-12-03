# Proposal

## Why

An agent that connects to the factory over MCP gets about 50 tools and a one-line
`instructions` string. It does not learn how to work with the factory: when to
use the board versus a direct attempt, how to wait for a build, how to read a
failure, how to change real code, or how to wire an event agent. The console
operator in the UI has a longer hand-written system prompt, so the two surfaces
give agents different advice, and neither can load more detail on demand.

Stored skills already exist (`/api/skills`, the `*_skill` tools, and
`workbench://skills`), but MCP hosts cannot discover them as skills. The
Skills extension (`io.modelcontextprotocol/skills`, SEP-2640) is implemented by
`rmcp` 3.12.1, which the server already uses.

## What Changes

- **Built-in factory skills.** Ship six read-only skills with the binary, one
  per job an agent does with the factory. Each is a directory: a short
  `SKILL.md` plus `references/` loaded on demand, and `scripts/` where a local
  helper earns its place.

  | Skill                 | Job                                                          | Extra files                                                       |
  | --------------------- | ------------------------------------------------------------ | ----------------------------------------------------------------- |
  | `workbench-factory`   | Entry point: mental model, ground rules, which skill to load | `references/concepts.md`, `references/tools.md` (generated)       |
  | `shipping-attempts`   | Submit an attempt, wait with tasks, verify the deployment    | `references/app-contract.md`, `references/writing-prompts.md`, `scripts/check-deployment.sh` |
  | `working-the-board`   | Cards, stages, auto-start, retries, success routing, triage  | `references/stage-routing.md`                                     |
  | `changing-code`       | Code workspaces: open, edit, check, diff, publish a PR       | `references/workspace-limits.md`, `references/publish-checklist.md` |
  | `diagnosing-failures` | Read a failed attempt, decide retry versus fix               | `references/failure-catalog.md`                                   |
  | `event-agents`        | Skills, agents, triggers, deliveries, runs                   | `references/placeholders.md`, `references/agent-tools.md`, `scripts/send-test-webhook.sh` |

  The factory lists built-ins with stored skills, so HTTP, MCP tools, and
  event agents share one catalog. Creating, updating, or deleting a skill with
  a built-in name is rejected.
- **Read skill files everywhere.** A new registry operation `read_skill_file`
  (`GET /api/skills/{name}/files/{path}`, MCP tool) returns one file of a
  skill, so the console operator and clients without the extension can load
  references.
- **Skills over MCP.** Declare the Skills extension with directory reads.
  `skills/list` and `skills/get` return every skill at
  `skill://<name>/SKILL.md` with a digest manifest of all its files;
  `resources/read` and `resources/directory/read` serve the files.
- **Same advice on both surfaces.** The console operator's system prompt is
  the `workbench-factory` body plus an index of the other skills; MCP
  `instructions` point to the same skill. Both agents load the rest on demand.
- **BREAKING:** remove the `workbench://skills` root and the
  `workbench://skills/{name}` template; `skill://` replaces them. Skill JSON
  gains `builtin` and `files`.

## Capabilities

### New Capabilities

- `factory-skills`: built-in, read-only skills shipped with the factory, the
  skill file operation, and their use as the console operator's guidance.

### Modified Capabilities

- `mcp-surface`: Skills extension, `skill://` resources and directory reads,
  instructions that point to the built-in skill, the `read_skill_file` tool,
  and removal of the `workbench://skills` resources.

## Impact

- `workbench-core`: embedded skill tree, `Skill.builtin`/`files`, factory merge
  and name reservation, `read_skill_file` operation, generated tool reference.
- `workbench-server`: HTTP route, MCP handler, console system prompt.
- Docs: `docs/mcp-protocol-assessment.md` (P9), README MCP section, verify
  skill.
- No storage change: built-ins are not persisted; stored skills stay single-file.

## Non-goals

- Editing skills in the UI.
- Multi-file stored skills.
- Running skill scripts on the server; scripts are for the client's machine.
- Replacing the existing prompts; they stay as slash-command entry points and
  name the skill to load.
