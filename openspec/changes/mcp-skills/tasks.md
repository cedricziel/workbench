# Tasks

## 1. Skill catalog (workbench-core)

- [ ] 1.1 Add `Skill.builtin` and `Skill.files`; render `SKILL.md` text for
      any skill
- [ ] 1.2 Embed `crates/workbench-core/skills/` with `include_dir`; build
      built-ins with digests; generate `workbench-factory/references/tools.md`
      from the registry
- [ ] 1.3 Merge built-ins in `Factory::list_skills`/`get_skill`; reject
      create/update/delete of built-in names with `409`; work without an event
      store
- [ ] 1.4 Add the `read_skill_file` operation with path validation
- [ ] 1.5 Consistency tests: mentioned tools exist, links resolve, SEP-2640
      validation passes, router body at most 8 KiB

## 2. Skill content

- [ ] 2.1 `workbench-factory` (router, `references/concepts.md`)
- [ ] 2.2 `shipping-attempts` (+ `app-contract.md`, `writing-prompts.md`,
      `scripts/check-deployment.sh`)
- [ ] 2.3 `working-the-board` (+ `stage-routing.md`)
- [ ] 2.4 `changing-code` (+ `workspace-limits.md`, `publish-checklist.md`)
- [ ] 2.5 `diagnosing-failures` (+ `failure-catalog.md`)
- [ ] 2.6 `event-agents` (+ `placeholders.md`, `agent-tools.md`,
      `scripts/send-test-webhook.sh`)

## 3. Surfaces (workbench-server)

- [ ] 3.1 HTTP route `GET /api/skills/{name}/files/{*path}`
- [ ] 3.2 MCP: declare the Skills extension with directory reads; implement
      `skills/list`, `skills/get`, `resources/directory/read`, and `skill://`
      reads; remove `workbench://skills`
- [ ] 3.3 Point `instructions` and the workflow prompts at the skills
- [ ] 3.4 Console operator prompt: router body plus skill index
- [ ] 3.5 Integration tests for HTTP, MCP, and the operator prompt

## 4. Docs

- [ ] 4.1 `docs/mcp-protocol-assessment.md` (P9 implemented), README MCP section
- [ ] 4.2 Verify skill: `skills/list` and a digest check
