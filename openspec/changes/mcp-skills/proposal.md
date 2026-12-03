# Proposal

## Why

An agent that connects to the factory over MCP gets 40 tools and a one-line
`instructions` string. It does not learn how to work with the factory: when to
use the board versus a direct attempt, how to wait for a build, how to read a
failure, or how to check a deployment. The console operator in the UI has a
longer hand-written system prompt, so the two surfaces give agents different
guidance, and neither can be read or extended by the agent on demand.

Stored skills already exist (`/api/skills`, the `*_skill` tools, and
`workbench://skills`), but MCP hosts cannot discover them as skills. The
Skills extension (`io.modelcontextprotocol/skills`, SEP-2640) is now
implemented by `rmcp` 3.12.1, which the server already uses.

## What Changes

- **Built-in factory skill.** Ship a read-only `workbench-factory` skill with
  the binary: best practices for developing with the factory (projects,
  attempts, the board, code workspaces, waiting, failures, deployment checks).
  The factory lists it with stored skills, so HTTP, MCP tools, and event agents
  see the same catalog. Creating, updating, or deleting a skill with a built-in
  name is rejected.
- **Skills over MCP.** Declare the Skills extension. `skills/list` and
  `skills/get` return every skill (built-in and stored) at
  `skill://<name>/SKILL.md` with a digest manifest, and `resources/read` serves
  the `SKILL.md` text with YAML frontmatter.
- **One source of guidance.** The console operator's system prompt and the MCP
  `instructions` both come from the built-in skill, so the UI agent and MCP
  clients read identical guidance.
- **BREAKING:** remove the `workbench://skills` root and the
  `workbench://skills/{name}` template; `skill://` replaces them. Skill JSON
  gains a `builtin` boolean.

## Capabilities

### New Capabilities

- `factory-skills`: built-in, read-only skills shipped with the factory and
  their use as the console operator's guidance.

### Modified Capabilities

- `mcp-surface`: Skills extension, `skill://` resources, instructions derived
  from the built-in skill, and removal of the `workbench://skills` resources.

## Impact

- `workbench-core`: built-in skill catalog, `Skill.builtin`, factory merge and
  name reservation.
- `workbench-server`: MCP handler (skills methods, capability, resource reads),
  console system prompt.
- Docs: `docs/mcp-protocol-assessment.md` (P9 status), README MCP section.
- No storage change: built-ins are not persisted.

## Non-goals

- Editing skills in the UI.
- Multi-file stored skills or `resources/directory/read`.
- Replacing the existing prompts; they stay as slash-command entry points.
