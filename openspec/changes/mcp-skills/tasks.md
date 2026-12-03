# Tasks

## 1. Built-in skill catalog (workbench-core)

- [ ] 1.1 Add `crates/workbench-core/skills/workbench-factory/SKILL.md` with
      frontmatter and the factory best practices
- [ ] 1.2 Add `Skill.builtin`, `builtin_skills()`, and a test that every tool
      name in the body exists in the registry
- [ ] 1.3 Merge built-ins in `Factory::list_skills`/`get_skill`; reject
      create/update/delete of built-in names with `409`; work without an event
      store
- [ ] 1.4 Render `SKILL.md` text for any skill (`Skill::skill_md`)

## 2. MCP surface (workbench-server)

- [ ] 2.1 Declare the Skills extension; implement `list_skills` and
      `get_skill` with digest manifests
- [ ] 2.2 Serve `skill://<name>/SKILL.md` in `resources/read`; remove the
      `workbench://skills` root and template
- [ ] 2.3 Point `instructions` at the built-in skill
- [ ] 2.4 Integration tests: list, get, read and verify digest, unknown skill

## 3. Console operator

- [ ] 3.1 Build the operator system prompt from the built-in skill body

## 4. Docs

- [ ] 4.1 Update `docs/mcp-protocol-assessment.md` (P9 implemented) and the
      README MCP section
- [ ] 4.2 Extend the verify skill with a `skills/list` check
