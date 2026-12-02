# Tasks

## 4. Tool safety, Markdown, and test harness

- [ ] 4.1 Add `isError`, `approval`, and `respondToApproval` to the UI tool props and replace every `result as SuccessShape` cast with a validated narrowing; verify a failed `submit_attempt` renders an error card and never dereferences `logs`.
- [ ] 4.2 Add a per-part React error boundary with a fallback card; verify a deliberately throwing tool renderer leaves later messages and the composer usable.
- [ ] 4.3 Add `@assistant-ui/react-markdown` and render assistant text with `MarkdownTextPrimitive`, fenced code blocks, and links that open top-level; verify emphasis, lists, code, and a `<script>` payload render inert.
- [ ] 4.4 Replace the `as never` casts in `App.tsx` and `runtime.tsx` with `ChatModelRunResult`/tool-component types and add a runtime guard for `ChatPart`; verify `pnpm build` type-checks without casts.
- [ ] 4.5 Add Vitest + jsdom + Testing Library and a mocked-runtime harness; verify component tests cover a successful tool card, a failed tool card, a result arriving for an existing tool call in place, and Markdown.
- [ ] 4.6 Set `maxSteps` and add a guard/test proving a completed run invokes the adapter once and a partial tool call cannot duplicate a write; verify a scripted run calls the adapter once.

## 5. Conversation controls and accessibility

- [ ] 5.1 Add `ActionBarPrimitive.Copy`, `Reload`, and `Edit` with `EditComposer`; verify copy writes the message and edit resends from the edited message.
- [ ] 5.2 Add `BranchPickerPrimitive`; verify regenerating a reply creates a second branch and both are navigable in-session.
- [ ] 5.3 Enable `unstable_enableMessageQueue` on `useLocalRuntime` and render `ComposerPrimitive.Queue`/`QueueItemPrimitive`; verify a second send while streaming is queued and sent on settle.
- [ ] 5.4 Group consecutive tool calls with `MessagePrimitive.GroupedParts` and render a run wrapper; verify a multi-tool turn shows one grouped card with the individual calls.
- [ ] 5.5 Add `ThreadPrimitive.ScrollToBottom`, `AuiIf` running/disabled states, and a busy indicator; verify a long stream can be followed and the busy state clears.
- [ ] 5.6 Add live-region and label semantics (`role="log"`, `aria-live`, `aria-busy`, labeled controls); verify a snapshot exposes the log and labels.
- [ ] 5.7 Set `unstable_insertNewlineOnTouchEnter` and an explicit Send button on touch; verify Enter inserts a newline on a coarse pointer.
- [ ] 5.8 Move the CSS to light/dark palettes and ensure status is not color-only; verify both schemes render readable cards and badges.
- [ ] 5.9 Add a project-scope context with `refreshProjects`/`selectProject`/`selectThread`; verify a project created in an unscoped thread is selected, and switching projects reloads the per-project thread list without reassigning the active thread.
- [ ] 5.10 Split the Markdown and tool renderers with lazy imports or Vite manual chunks; verify the initial chunk warning is gone and the console still renders.

## 6. Reasoning

- [ ] 6.1 Parse `delta.reasoning_content` and `delta.reasoning` in the OpenAI adapter and emit a cumulative `reasoning` part; verify an adapter test with reasoning chunks.
- [ ] 6.2 Persist and stream reasoning parts through `/api/chat` and render a collapsed `Reasoning` disclosure; verify reasoning is separate from the answer text.

## 7. Durable conversation history

- [ ] 7.1 Add `Thread`, `ThreadMessage`, and `ConversationStore` types/port in `workbench-core` and implement it for `SqliteStore` with additive `threads`, `messages`, and `approvals` tables in `workbench.db`; verify store tests create, list, filter, update, replace messages, and delete, and existing project/attempt rows are unchanged.
- [ ] 7.2 Wire the conversation store in `Server::build`; verify an existing data directory gains the tables without a `user_version` change or data rewrite, and no separate conversation database is created.
- [ ] 7.3 Add `GET/POST /api/threads` and `GET/PATCH/DELETE /api/threads/:id` with `project_id` filtering, validation, project existence checks, and `409` for moving a scoped thread; verify API tests for create, list order/filter, rename, adoption, delete, and errors.
- [ ] 7.4 Require `thread_id` on `POST /api/chat`, replace the thread's active message path each turn, and persist the assistant result; verify a reload returns the same transcript.
- [ ] 7.5 Persist a partial assistant message as `incomplete` on client disconnect and mark in-flight messages `incomplete` on restart; verify both paths.
- [ ] 7.6 Derive and edit thread titles; verify the first user message titles an untitled thread and an explicit title is preserved.
- [ ] 7.7 Implement the assistant-ui thread-list and history adapters and a per-project sidebar using `ThreadListPrimitive`; verify new thread, project filter, switch, rename, delete, and reload.
- [ ] 7.8 Associate a thread with the selected project at creation, adopt a project created in an unscoped thread, reject moving a scoped thread, and clear the association when the project disappears; verify each path.
- [ ] 7.9 Switch projects through the selector: reload the project's thread list and open its most recent thread or a new one; verify the previous thread keeps its project and is still listed there.

## 8. Write-tool approvals

- [ ] 8.1 Add `requires_action` to the chat status and an `approval` field to tool-call parts; verify serialization and the streaming contract tests.
- [ ] 8.2 Pause before any tool with `readOnlyHint:false`, persist the pending approval, and stream the approval part without executing; verify no project or attempt is created before a decision.
- [ ] 8.3 Resume on allow by verifying the approval id against the thread, executing the tool, and continuing the model loop; verify the result and final reply.
- [ ] 8.4 Resume on deny with a declined tool result and let the model respond; verify no write and a readable error card.
- [ ] 8.5 Reject unknown, mismatched, or already-decided approvals without executing; verify tests.
- [ ] 8.6 Render Allow/Deny in the write-tool card with `respondToApproval`, yield `requires-action` from the adapter, and resume the runtime; verify allow, deny, and reload-with-pending in component tests.
- [ ] 8.7 Count approval resumptions toward the eight-turn bound; verify the bound still stops a looping run.

## 9. Verification and documentation

- [ ] 9.1 Add a Playwright smoke test with mocked `/api/projects` and `/api/chat` that renders the console, a tool card, and an error card; verify it runs in CI or is explicitly skipped when browsers are unavailable.
- [ ] 9.2 Update `.opencode/skills/verify/SKILL.md` with thread create/list/reload/delete, tool error, approval, and Markdown checks; verify the skill against a local instance.
- [ ] 9.3 Update `docs/architecture.md` and `README.md` with the additive conversation tables in `workbench.db`, per-project thread API, approval flow, and the active-branch limitation; verify the documented routes and env names.
- [ ] 9.4 Run `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cd ui && pnpm test && pnpm build`, and `python3 scripts/test_deploy_truenas.py`; verify all pass.
