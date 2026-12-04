# Tasks

## 1. Metadata endpoint

- [x] 1.1 Answer `404` for `/.well-known/oauth-protected-resource` in every
      auth mode and keep the route public
- [x] 1.2 Keep `WWW-Authenticate` as plain `Bearer`, without `resource_metadata`

## 2. OTLP relay challenge

- [x] 2.1 Treat `/otlp/` as a JSON surface so an unauthenticated relay request
      gets `401` with `WWW-Authenticate: Bearer`, not a `302`
- [x] 2.2 Test the `401`, the header, the absent `Location`, and that the
      collector receives nothing

## 3. Specs

- [x] 3.1 Delta removing the "Protected-resource metadata" requirement
- [ ] 3.2 Archive this change after merge so `openspec/specs/mcp-surface`
      drops the requirement
