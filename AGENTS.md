# AGENTS.md

Workbench is a Rust software factory: a request goes in, a generated app is
built and deployed. One pipeline, adapters at the edges, two surfaces (HTTP/UI
and MCP). Read [docs/architecture.md](docs/architecture.md) before changing the
pipeline or the ports.

## Commands

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 scripts/test_deploy_truenas.py
python3 scripts/test_registry_digest.py
python3 scripts/test_release_check.py
python3 scripts/test_registry_retag.py
python3 scripts/test_release_notes.py
python3 scripts/test_forgejo_release.py
```

Behavioral smoke tests (server, HTTP pipeline, deployed page, MCP handshake)
live in [.opencode/skills/verify/SKILL.md](.opencode/skills/verify/SKILL.md).
Run the verify skill before opening a PR.

## Layout

```
crates/workbench-core/      domain, ports, pipeline, store
crates/workbench-adapters/  agent, builder, deployer, repository adapters
crates/workbench-server/    HTTP API + UI, MCP stdio server, binary
deploy/truenas/             TrueNAS SCALE compose template
scripts/                    deploy script + mock-API test
docs/                       architecture and deployment
openspec/                   specs and planned changes
```

## Rules

- **No backwards compatibility.** Change routes, JSON shapes, trait
  signatures, and storage layouts outright. Do not add legacy aliases,
  fallbacks, dual reads, or data migrations. A fresh database and disk layout
  is the expected upgrade path.
- Surfaces call `Factory`; only wiring code may choose adapters.
- Add a failing test first for behavior changes when practical, and a test
  for every new adapter boundary.
- Conventional commits, small atomic commits, reviewable PRs. Keep the main
  branch shippable.
- Deploying generated apps (`Deployer` port) and deploying the factory itself
  (CI to hive) are separate paths; do not merge them.

## OpenSpec

Behavior lives in `openspec/specs/`. Work is planned as a change in
`openspec/changes/<name>/` (proposal, delta specs, design, tasks).

```sh
openspec list
openspec status --change <name>
openspec validate <name>
```

Plan before coding: create or update a change, get the artifacts reviewed, then
implement it with the apply workflow. Do not edit project code while writing
planning artifacts. Archiving a change updates the specs; never hand-edit
archived changes.

## Environment

Runtime config is documented in [README.md](README.md#configuration). Factory
self-deploy requires the repository secrets listed in
[docs/deployment.md](docs/deployment.md).
