# Design

## Context

See `proposal.md` for motivation and `specs/live-updates/spec.md` for the
behavior contract. Today `Factory` writes every state change through `Store`,
and the console reads projects once and freezes tool results in assistant-ui
messages. There is no push channel between them.

Two threads are adjacent and constrain this design:

- `postgres-store-and-queue` owns the database schema, the durable queue, and
  any out-of-process fan-out. It plans `LISTEN/NOTIFY` only as a wakeup
  optimization; nothing event-shaped exists there yet.
- `conversational-console-hardening` owns project selection, per-project thread
  lists, and approvals in the same UI files. Live state must sit underneath
  those features, not compete with them.

## Goals / Non-Goals

**Goals:**

- One in-process event contract emitted by `Factory`, independent of the store
  adapter and the number of server surfaces.
- One SSE endpoint the console subscribes to, with explicit resync semantics
  instead of silent gaps.
- Live state as an overlay on assistant-ui tool snapshots, so existing cards
  keep working and no runtime internals change.
- A publisher seam that a future Postgres `LISTEN/NOTIFY` listener or worker
  completion hook can feed without touching the endpoint or the UI.

**Non-Goals:**

- Event persistence, replay, cursors, or at-least-once delivery.
- Multi-process fan-out. The in-process broadcast is the only source in this
  change; the queue thread can add a listener that publishes into it.
- MCP exposure of events. `wait_for_attempt` and MCP tool shapes are unchanged.
- Work-item, stage, or board events. The kanban change extends the enum.
- Authentication or authorization of the event stream; the whole skeleton
  assumes a trusted network.

## Decisions

### Publish from `Factory`, not from the store or HTTP handlers

Every mutation already funnels through `Factory`, and surfaces must not be able
to skip stages. Emitting in `Factory` means HTTP, MCP, chat, and any future
surface produce the same events, and a store adapter swap cannot change them.

`Factory` owns a `tokio::sync::broadcast::Sender<Event>` created inside
`Factory::new` at capacity 256, so no constructor or wiring signature changes.
`subscribe()` exposes a receiver. A send with no subscribers returns an error
that is deliberately ignored: a change without a listener is not a failure.

Attempt writes are centralized in a private `persist_attempt` helper that calls
`Store::update_attempt` and then publishes `attempt.updated`. Today the direct
writes are in `transition`, the post-commit log line, and the failure path; the
helper keeps a future write from silently skipping the event. `submit_attempt`
publishes `attempt.queued` after the insert.

Alternatives considered: a `Store` decorator (only sees rows, not deployment
activation, and couples events to persistence), and an HTTP-layer publisher
(misses MCP and chat, and duplicates per surface).

### Named SSE frames with a snapshot-on-connect resync

`GET /api/events` sends:

```
event: resync
data: {}

event: project.created
data: {"id":"…","slug":"…", …}

event: attempt.updated
data: {"id":"…","stage":"building","logs":[…], …}
```

`resync` on every connection removes the connect-then-fetch race without an
event log: subscribe first, then snapshot. Duplicate delivery is harmless
because the client's reducer is idempotent upserts.

Each frame also carries a process-local monotonic sequence in `id:` (an
`AtomicU64` on the publisher), and `resync` carries the current value. `id:`
gives subscribers a cheap gap check and matches SSE reconnect semantics, but it
is not durable: a restart resets it, and the reconnect still starts with
`resync`. The browser sends `Last-Event-ID` on reconnect; the server ignores it
because it cannot replay, and `resync` is the answer either way.

`resync` is also the lag signal. `BroadcastStream` reports `Lagged(n)`; the
handler maps it to a `resync` frame and keeps the connection open. Keep-alive
comments every 15 seconds defeat idle proxy timeouts. Headers are
`text/event-stream`, `cache-control: no-cache`, `x-accel-buffering: no`.

`Event` lives in `crates/workbench-core/src/event.rs` and is re-exported as
`workbench_core::Event`. It is one enum with `name()` and `payload()` so the SSE
handler, tests, and a future listener share one wire vocabulary. The SSE writer
calls those two methods and has no per-variant match, so a new variant such as
`work_item.moved` is forwarded automatically once its `name()`/`payload()` arms
exist.

Alternatives considered: WebSockets (bidirectional not needed), long polling
(latency and duplicate reads), and putting `/api/events` in the operation
registry (it has no JSON request/response pair and no MCP tool, so registry
parity would force a fake tool).

### Live store as a context, snapshots as fallback

The UI gets `LiveProvider`: one `EventSource`, a projects array, an attempts
map, and a deleted-project set. `useLiveAttempt(id)` and
`useLiveProject(id)` return the live copy or `undefined`. Cards resolve
`live ?? snapshot`, so a card rendered from a tool result keeps its content
until an event supersedes it, and an unsubscribed entity still renders.

`project.created`/`project.updated` upsert, `project.deleted` removes and marks
the id deleted, `attempt.queued`/`attempt.updated` upsert,
`deployment.activated` fills the deployment link if the attempt is known, and
`resync` triggers a refetch of projects plus every attempt id currently held.
Unknown event names and malformed payloads are ignored, not fatal.

The provider owns entity data only; `App` keeps project selection and the
existing `localStorage` behavior. `selectProject` may upsert optimistically, but
the event is the source of truth once it arrives. This lets the conversation
change move selection into its own scope context without moving live state.

`App.tsx` edits stay narrow: read the project list from the provider and leave
`projectId`, `localStorage`, the selection context, and `ProjectSidebar`'s prop
contract untouched. The selection context is `ScopeContext` today and becomes
`ShellContext` with the `ChatPage` extraction; live state never depends on
which one is present. The provider itself is mounted in `ui/src/main.tsx`
around `<App/>`, so it sits at the composition root and no later `App`/
`AppShell`/`ChatPage` split has to move it. The shell/nav split belongs to the
kanban change, which lands after this one. The `ChatPage` extraction may land
before or after and rebases mechanically; if it lands first, `App.tsx` starts
from `ShellContext` and the existing project props, with the same live
provider above it.

Alternatives considered: polling every few seconds (easy but defeats the
point, and still shows stale logs on a slow interval), and patching
assistant-ui message parts in place (runtime internals, lost on reload, and
duplicates state).

## Event contract

| Event                  | Payload                                          |
| ---------------------- | ------------------------------------------------ |
| `project.created`      | project JSON                                     |
| `project.updated`      | project JSON                                     |
| `project.deleted`      | project JSON with `deleted_at` set               |
| `attempt.queued`       | attempt JSON                                     |
| `attempt.updated`      | attempt JSON with stage, logs, error, deployment |
| `deployment.activated` | `{ project_id, attempt_id, url }`                |
| `resync`               | `{ "seq": <current sequence> }`                  |

The SSE `event:` field is the type, `id:` is the sequence, and `data:` is the
payload. Attempt payloads are the full serialized attempt, so `project_id` and
future fields such as `work_item_id` need no special event.

The endpoint is same-origin: the console opens `new EventSource("/api/events")`,
so the browser sends same-origin cookies automatically. It carries no CORS
headers, and a mismatched `Origin` is rejected with `403` using the same check
as `/mcp`. When authentication lands, the route sits behind the same session
cookie and middleware as the rest of the API; there is no query-token exception
or unauthenticated bypass.

Events are emitted after the store write (and after the deployment pointer
moves for activation). A failed write emits nothing. The enum is additive:
unknown names are ignored by clients, and the kanban change can add
`work_item.*` without a version bump.

Names are dot-separated and versionless. `attempt.updated` covers both stage
changes and log writes because every subscriber wants the same full attempt;
splitting it into `attempt.stage` and `attempt.log` would double the frames for
no client benefit today. A finer event can be added additively later if a
consumer needs to subscribe to stages only.

## Risks / Trade-offs

- **Lost events for a slow subscriber** → broadcast lag produces `resync`, and
  the client refetches; no silent gaps, but no replay either.
- **Duplicate or out-of-order delivery across connections** → all payloads are
  absolute entity snapshots and the reducer is an upsert, so duplicates and
  late frames converge.
- **Chatty updates during builds** → one event per persisted stage/log write,
  not per byte; the 256-event buffer absorbs bursts and lag degrades to
  `resync`.
- **EventSource through a buffering proxy** → explicit no-cache/no-buffering
  headers plus keep-alive comments; if a proxy still buffers, snapshots remain
  correct and the stream degrades to delayed updates.
- **Merge conflicts in `App.tsx` with the conversational UI thread** → live
  state is an additive provider; selection and threads stay where that change
  puts them. Rebase before opening the PR.
- **Deletion visible only in the sidebar** → the provider keeps a deleted-id
  set so project cards can say "deleted" even after the list drops the row.

## Migration Plan

No schema, data, or route migration. Ship server and UI in the same image so
`/api/events` and its consumer land together. Rolling back removes the route
and the subscription; no cleanup is needed, and the UI falls back to today's
snapshot behavior.

## Open Questions

None blocking. Multi-process fan-out is deliberately deferred to
`postgres-store-and-queue`; its listener can call the same `Factory` publisher.
