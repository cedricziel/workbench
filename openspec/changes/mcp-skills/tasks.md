# Tasks

## 1. Skill catalog (workbench-core) — PR 1

- [ ] 1.1 Reject `--` in skill names
- [ ] 1.2 `Skill.builtin`, `Skill.files`, optional timestamps; deterministic
      `SKILL.md` rendering with a double-quoted description
- [ ] 1.3 Embed `crates/workbench-core/skills/` with `include_dir`; build
      built-ins with digests; generate `tools.md`, `agent-tools.md`, and
      `placeholders.md`
- [ ] 1.4 Merge built-ins in `Factory::list_skills`/`get_skill`; `409` for
      built-in names before the store; `400` for built-in skills on agents;
      built-ins without an event store
- [ ] 1.5 `read_skill_file` operation (registry, read-only) and
      `GET /api/skills/{name}/file?path=`
- [ ] 1.6 Shared guidance renderer; console operator uses it
- [ ] 1.7 Placeholder content for all six skills (frontmatter plus a short
      body), so the catalog and tests are real

## 2. Skill content — PR 2

- [ ] 2.1 `workbench-factory` body and `references/concepts.md`
- [ ] 2.2 `shipping-attempts` (+ `app-contract.md`, `writing-prompts.md`)
- [ ] 2.3 `working-the-board` (+ `stage-routing.md`)
- [ ] 2.4 `changing-code` (+ `workspace-limits.md`, `publish-checklist.md`)
- [ ] 2.5 `diagnosing-failures` (+ `failure-catalog.md`)
- [ ] 2.6 `event-agents` body
- [ ] 2.7 Content tests: tool mentions, links, 8 KiB guidance cap

## 3. MCP surface (workbench-server) — PR 3

- [ ] 3.1 Declare the Skills extension with directory reads; implement
      `skills/list`, `skills/get`, `resources/directory/read`, and `skill://`
      reads with caching hints
- [ ] 3.2 Remove `workbench://skills` resources
- [ ] 3.3 `instructions` = shared guidance; workflow prompts name their skill
- [ ] 3.4 Integration tests, including rmcp `Skill::validate` on every
      built-in and a digest round-trip

## 4. Docs — PR 3

- [ ] 4.1 `docs/architecture.md`, `docs/mcp-protocol-assessment.md` (P9),
      README MCP section
- [ ] 4.2 Verify skill: `skills/list` and a digest check
