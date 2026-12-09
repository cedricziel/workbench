import {
  Component,
  createContext,
  useEffect,
  useContext,
  useRef,
  useState,
  type ComponentProps,
  type ReactElement,
  type ReactNode,
} from "react";
import {
  ActionBarPrimitive,
  AuiIf,
  AssistantRuntimeProvider,
  BranchPickerPrimitive,
  ComposerPrimitive,
  ErrorPrimitive,
  MessagePartPrimitive,
  MessagePrimitive,
  QueueItemPrimitive,
  ThreadListItemPrimitive,
  ThreadListPrimitive,
  ThreadPrimitive,
  useAui,
  useAuiState,
  useRemoteThreadListRuntime,
} from "@assistant-ui/react";
import { MarkdownTextPrimitive } from "@assistant-ui/react-markdown";
import { isAttempt, type Attempt } from "./attempts";
import { useLiveAttempt, useLiveProject, useProjectDeleted } from "./live";
import { isProject, type Project } from "./projects";
import { RepositoryLink } from "./repositorylink";
import { useFactoryRuntime } from "./runtime";
import { useShell } from "./shell";
import { useThreadListAdapter } from "./threads";

type ToolProps = {
  toolName: string;
  args?: unknown;
  result?: unknown;
  status?: { type: string };
  isError?: boolean;
  approval?: { id: string; approved?: boolean };
  respondToApproval?: (decision: {
    approved: boolean;
    reason?: string;
  }) => void;
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function itemsOf<T>(
  value: unknown,
  guard: (item: unknown) => item is T,
): T[] | null {
  if (!isRecord(value) || !Array.isArray(value.items)) return null;
  return value.items.every(guard) ? value.items : null;
}

function errorMessage(result: unknown): string | null {
  return isRecord(result) && typeof result.error === "string"
    ? result.error
    : null;
}

function TextPart() {
  return (
    <p className="text-part">
      <MessagePartPrimitive.Text />
    </p>
  );
}

export function MarkdownText() {
  return <MarkdownTextPrimitive className="text-part markdown" />;
}

function ReasoningPart() {
  return (
    <details className="reasoning">
      <summary>Reasoning</summary>
      <div className="reasoning-body">
        <MessagePartPrimitive.Text />
      </div>
    </details>
  );
}

export class ToolBoundary extends Component<
  { toolName: string; children: ReactNode },
  { failed: boolean }
> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    if (this.state.failed) {
      return (
        <div className="tool-card tool-error" role="alert">
          <div className="tool-head">
            <span className="tool-title">{this.props.toolName}</span>
            <span className="stage failed">render error</span>
          </div>
          <p className="failure">
            This tool card failed to render. The rest of the thread is still
            usable.
          </p>
        </div>
      );
    }
    return this.props.children;
  }
}

function Card({
  title,
  tone,
  children,
}: {
  title: string;
  tone?: string;
  children: ReactNode;
}) {
  return (
    <div className="tool-card">
      <div className="tool-head">
        <span className="tool-title">{title}</span>
        {tone ? <span className={`stage ${tone}`}>{tone}</span> : null}
      </div>
      {children}
    </div>
  );
}

function ProjectLink({ project }: { project: Project }) {
  return (
    <a href={project.url} target="_blank" rel="noreferrer">
      {project.url}
    </a>
  );
}

function ProjectCard({ project }: { project: Project }) {
  const live = useLiveProject(project.id);
  const deleted = useProjectDeleted(project.id);
  if (deleted) {
    return (
      <Card title={`Project ${project.slug}`} tone="failed">
        <p className="failure">This project was deleted.</p>
        <p className="muted">{project.name}</p>
      </Card>
    );
  }
  const current = live ?? project;
  return (
    <Card title={`Project ${current.slug}`}>
      <div className="card-meta">
        <span>{current.name}</span>
        <ProjectLink project={current} />
      </div>
      <RepositoryLink className="subtle" reference={current.repository_url} />
    </Card>
  );
}

function AttemptCard({ attempt }: { attempt: Attempt }) {
  const live = useLiveAttempt(attempt.id);
  const current = live ?? attempt;
  return (
    <Card title={`Attempt ${current.stage}`} tone={current.stage}>
      <p className="prompt">{current.prompt}</p>
      {current.error ? <p className="failure">{current.error}</p> : null}
      {current.deployment ? (
        <a
          className="deploy-link"
          href={current.deployment.url}
          target="_blank"
          rel="noreferrer"
        >
          Open deployment
        </a>
      ) : null}
      <details>
        <summary>Logs ({current.logs.length})</summary>
        <pre>
          {current.logs
            .map(
              (line) =>
                `${new Date(line.at).toLocaleTimeString()}  ${line.message}`,
            )
            .join("\n")}
        </pre>
      </details>
    </Card>
  );
}

function ProjectRow({ project }: { project: Project }) {
  const live = useLiveProject(project.id);
  const deleted = useProjectDeleted(project.id);
  const current = live ?? project;
  return (
    <li>
      <span className="slug">{current.slug}</span>
      {deleted ? (
        <span className="stage failed">deleted</span>
      ) : (
        <ProjectLink project={current} />
      )}
    </li>
  );
}

function AttemptRow({ attempt }: { attempt: Attempt }) {
  const live = useLiveAttempt(attempt.id);
  const current = live ?? attempt;
  return (
    <li>
      <span className={`stage ${current.stage}`}>{current.stage}</span>
      <span className="attempt-prompt">{current.prompt}</span>
    </li>
  );
}

function RunningCard({ toolName, args }: { toolName: string; args: unknown }) {
  return (
    <Card title={toolName} tone="running">
      <pre className="args">{JSON.stringify(args ?? {}, null, 2)}</pre>
    </Card>
  );
}

export function ToolErrorCard({
  toolName,
  args,
  message,
}: {
  toolName: string;
  args?: unknown;
  message: string;
}) {
  return (
    <div className="tool-card tool-error" role="alert">
      <div className="tool-head">
        <span className="tool-title">{toolName}</span>
        <span className="stage failed">failed</span>
      </div>
      <p className="failure">{message}</p>
      <details>
        <summary>Arguments</summary>
        <pre className="args">{JSON.stringify(args ?? {}, null, 2)}</pre>
      </details>
    </div>
  );
}

export function ProjectTool({ toolName, args, result, isError }: ToolProps) {
  if (isError) {
    return (
      <ToolErrorCard
        toolName={toolName}
        args={args}
        message={errorMessage(result) ?? "The project tool failed."}
      />
    );
  }
  if (result === undefined) {
    return <RunningCard toolName={toolName} args={args} />;
  }
  if (isProject(result)) return <ProjectCard project={result} />;
  return <ToolFallback toolName={toolName} args={args} result={result} />;
}

export function CreateProjectTool(props: ToolProps) {
  const { selectProject } = useShell();
  const project =
    !props.isError && isProject(props.result) ? props.result : null;

  useEffect(() => {
    if (project) selectProject(project);
  }, [project, selectProject]);

  return <ProjectTool {...props} />;
}

export function ProjectsTool({ toolName, args, result, isError }: ToolProps) {
  if (isError) {
    return (
      <ToolErrorCard
        toolName={toolName}
        args={args}
        message={errorMessage(result) ?? "The project list failed."}
      />
    );
  }
  if (result === undefined) {
    return <RunningCard toolName={toolName} args={args} />;
  }
  const projects = itemsOf(result, isProject);
  if (!projects) {
    return <ToolFallback toolName={toolName} args={args} result={result} />;
  }
  return (
    <Card
      title={`${projects.length} project${projects.length === 1 ? "" : "s"}`}
    >
      {projects.length === 0 ? (
        <p className="muted">No projects yet.</p>
      ) : (
        <ul className="compact-list">
          {projects.map((project) => (
            <ProjectRow key={project.id} project={project} />
          ))}
        </ul>
      )}
    </Card>
  );
}

export function AttemptTool({ toolName, args, result, isError }: ToolProps) {
  if (isError) {
    return (
      <ToolErrorCard
        toolName={toolName}
        args={args}
        message={errorMessage(result) ?? "The attempt tool failed."}
      />
    );
  }
  if (result === undefined) {
    return <RunningCard toolName={toolName} args={args} />;
  }
  if (isAttempt(result)) return <AttemptCard attempt={result} />;
  return <ToolFallback toolName={toolName} args={args} result={result} />;
}

export function AttemptsTool({ toolName, args, result, isError }: ToolProps) {
  if (isError) {
    return (
      <ToolErrorCard
        toolName={toolName}
        args={args}
        message={errorMessage(result) ?? "The attempt list failed."}
      />
    );
  }
  if (result === undefined) {
    return <RunningCard toolName={toolName} args={args} />;
  }
  const attempts = itemsOf(result, isAttempt);
  if (!attempts) {
    return <ToolFallback toolName={toolName} args={args} result={result} />;
  }
  return (
    <Card
      title={`${attempts.length} attempt${attempts.length === 1 ? "" : "s"}`}
    >
      {attempts.length === 0 ? (
        <p className="muted">No attempts yet.</p>
      ) : (
        <ul className="compact-list">
          {attempts.map((attempt) => (
            <AttemptRow key={attempt.id} attempt={attempt} />
          ))}
        </ul>
      )}
    </Card>
  );
}

const DiscoveryChangeContext = createContext<(() => void) | null>(null);

function operationRows(args: unknown): { type: string; target: string }[] | null {
  if (!isRecord(args) || !Array.isArray(args.operations)) return null;
  const rows = args.operations.map((item) => {
    if (!isRecord(item) || typeof item.type !== "string") return null;
    const values = isRecord(item.arguments) ? item.arguments : {};
    const target = [values.name, values.title, values.situation, values.id, values.persona_id]
      .find((value) => typeof value === "string" && value.length > 0);
    return { type: item.type, target: typeof target === "string" ? target : "working set" };
  });
  return rows.every((row) => row !== null) ? rows as { type: string; target: string }[] : null;
}

export function DiscoveryTool(props: ToolProps) {
  const changed = useContext(DiscoveryChangeContext);
  const notified = useRef(false);
  const rows = operationRows(props.args);
  const readTool = props.toolName === "get_discovery" || props.toolName === "search_personas";

  useEffect(() => {
    if (
      props.toolName === "write_discovery" &&
      props.result !== undefined &&
      !props.isError &&
      !notified.current
    ) {
      notified.current = true;
      changed?.();
    }
  }, [changed, props.isError, props.result, props.toolName]);

  if (props.isError) {
    const decision = props.approval?.approved === false ? "The batch was denied." : null;
    const failedIndex = isRecord(props.result) && Number.isInteger(props.result.index)
      ? props.result.index as number
      : null;
    return (
      <div className="tool-card tool-error" role="alert">
        <div className="tool-head">
          <span className="tool-title">{props.toolName}</span>
          <span className="stage failed">{decision ? "denied" : "error"}</span>
        </div>
        {decision ? <p>{decision}</p> : null}
        <p className="failure">{errorMessage(props.result) ?? "The discovery tool failed."}</p>
        {rows ? <OperationList rows={rows} failedIndex={failedIndex} /> : null}
      </div>
    );
  }
  if (props.result === undefined && props.toolName !== "write_discovery") {
    return <RunningCard toolName={props.toolName} args={props.args} />;
  }
  const pending = props.approval && props.approval.approved === undefined && props.result === undefined;
  if (pending && !rows) return <ApprovalCard {...props} />;
  if (readTool) {
    if (props.result === undefined) return <RunningCard toolName={props.toolName} args={props.args} />;
    if (props.toolName === "get_discovery" && isRecord(props.result)) {
      const roster = Array.isArray(props.result.roster) ? props.result.roster.length : null;
      const stories = Array.isArray(props.result.stories) ? props.result.stories.length : null;
      const jobs = Array.isArray(props.result.jobs) ? props.result.jobs.length : null;
      if (roster !== null && stories !== null && jobs !== null) {
        return <Card title="Project discovery"><p>{roster} roster · {stories} stories · {jobs} jobs</p></Card>;
      }
    }
    if (props.toolName === "search_personas" && Array.isArray(props.result)) {
      return <Card title="Persona search"><p>{props.result.length} matching personas</p></Card>;
    }
    return <ToolFallback {...props} />;
  }

  if (!rows) return <ToolFallback {...props} />;
  if (pending) {
    return (
      <Card title="Approve write_discovery" tone="running">
        <p>Allow or deny this batch. Allowed records become an unapproved working set.</p>
        <OperationList rows={rows} />
        {props.respondToApproval ? (
          <div className="composer-actions">
            <button type="button" onClick={() => props.respondToApproval?.({ approved: true })}>Allow</button>
            <button type="button" className="stop" onClick={() => props.respondToApproval?.({ approved: false })}>Deny</button>
          </div>
        ) : null}
      </Card>
    );
  }
  if (props.approval?.approved === true && props.result === undefined) {
    return (
      <Card title="write_discovery" tone="running">
        <p>Allowed. Applying this batch. Successful records become an unapproved working set.</p>
        <OperationList rows={rows} />
      </Card>
    );
  }
  const allowed = props.approval?.approved === true;
  return (
    <Card title="write_discovery" tone={allowed ? "allowed" : "complete"}>
      <p>{allowed ? "Allowed" : "Completed"}. These records are in the unapproved working set.</p>
      <OperationList rows={rows} />
    </Card>
  );
}

function OperationList({
  rows,
  failedIndex = null,
}: {
  rows: { type: string; target: string }[];
  failedIndex?: number | null;
}) {
  return (
    <ul className="discovery-operation-list">
      {rows.map((row, index) => (
        <li key={`${row.type}-${index}`}>
          <strong>{row.type.replaceAll("_", " ")}</strong>
          <span>{row.target}</span>
          {failedIndex === index ? <span className="stage failed">failed</span> : null}
        </li>
      ))}
    </ul>
  );
}

export function ToolFallback({ toolName, args, result, isError }: ToolProps) {
  if (isError) {
    return (
      <ToolErrorCard
        toolName={toolName}
        args={args}
        message={errorMessage(result) ?? "The tool failed."}
      />
    );
  }
  if (result === undefined) {
    return <RunningCard toolName={toolName} args={args} />;
  }
  return (
    <Card title={toolName}>
      <pre className="args">{JSON.stringify(result, null, 2)}</pre>
    </Card>
  );
}

function safeTool(
  name: string,
  Tool: (props: ToolProps) => ReactElement,
): (props: ToolProps) => ReactElement {
  return function SafeTool(props: ToolProps) {
    return (
      <ToolBoundary toolName={name}>
        {props.approval &&
        props.approval.approved === undefined &&
        props.result === undefined ? (
          <ApprovalCard {...props} />
        ) : (
          <Tool {...props} />
        )}
      </ToolBoundary>
    );
  };
}

function safeDiscoveryTool(name: string): (props: ToolProps) => ReactElement {
  return function SafeDiscoveryTool(props: ToolProps) {
    return (
      <ToolBoundary toolName={name}>
        <DiscoveryTool {...props} />
      </ToolBoundary>
    );
  };
}

const toolComponents = {
  by_name: {
    create_project: safeTool("create_project", CreateProjectTool),
    get_project: safeTool("get_project", ProjectTool),
    list_projects: safeTool("list_projects", ProjectsTool),
    submit_attempt: safeTool("submit_attempt", AttemptTool),
    get_attempt: safeTool("get_attempt", AttemptTool),
    wait_for_attempt: safeTool("wait_for_attempt", AttemptTool),
    list_attempts: safeTool("list_attempts", AttemptsTool),
    get_discovery: safeDiscoveryTool("get_discovery"),
    search_personas: safeDiscoveryTool("search_personas"),
    write_discovery: safeDiscoveryTool("write_discovery"),
  },
  Fallback: safeTool("tool", ToolFallback),
};

function ApprovalCard({
  toolName,
  args,
  approval,
  respondToApproval,
}: ToolProps) {
  if (!approval || !respondToApproval) return null;
  return (
    <Card title={`Approve ${toolName}`} tone="running">
      <p>The assistant wants to run a write tool.</p>
      <pre className="args">{JSON.stringify(args, null, 2)}</pre>
      <div className="composer-actions">
        <button
          type="button"
          onClick={() => respondToApproval({ approved: true })}
        >
          Allow
        </button>
        <button
          type="button"
          className="stop"
          onClick={() => respondToApproval({ approved: false })}
        >
          Deny
        </button>
      </div>
    </Card>
  );
}

function ToolGroup({ children }: { children: ReactNode }) {
  return <div className="tool-group">{children}</div>;
}

type PartsComponents = NonNullable<
  ComponentProps<typeof MessagePrimitive.Parts>["components"]
>;

const assistantComponents = {
  Text: MarkdownText,
  Reasoning: ReasoningPart,
  tools: toolComponents,
  ToolGroup,
} as PartsComponents;

function UserMessage() {
  return (
    <MessagePrimitive.Root className="message user">
      <div className="bubble">
        <MessagePrimitive.Parts components={{ Text: TextPart }} />
      </div>
      <ActionBarPrimitive.Root className="message-actions">
        <ActionBarPrimitive.Copy>Copy</ActionBarPrimitive.Copy>
        <ActionBarPrimitive.Edit>Edit</ActionBarPrimitive.Edit>
      </ActionBarPrimitive.Root>
    </MessagePrimitive.Root>
  );
}

function EditMessage() {
  return (
    <MessagePrimitive.Root className="message user">
      <ComposerPrimitive.Root className="edit-composer">
        <ComposerPrimitive.Input
          className="composer-input"
          placeholder="Edit your message…"
          rows={2}
        />
        <div className="composer-actions">
          <ComposerPrimitive.Cancel className="stop">
            Cancel
          </ComposerPrimitive.Cancel>
          <ComposerPrimitive.Send className="send">Save</ComposerPrimitive.Send>
        </div>
      </ComposerPrimitive.Root>
    </MessagePrimitive.Root>
  );
}

function AssistantMessage() {
  return (
    <MessagePrimitive.Root className="message assistant">
      <div className="avatar">WB</div>
      <div className="assistant-body">
        <MessagePrimitive.Parts components={assistantComponents} />
        <MessagePrimitive.Error>
          <ErrorPrimitive.Root className="error">
            <ErrorPrimitive.Message />
          </ErrorPrimitive.Root>
        </MessagePrimitive.Error>
        <div className="assistant-footer">
          <ActionBarPrimitive.Root className="message-actions">
            <ActionBarPrimitive.Copy>Copy</ActionBarPrimitive.Copy>
            <ActionBarPrimitive.Reload>Regenerate</ActionBarPrimitive.Reload>
          </ActionBarPrimitive.Root>
          <BranchPickerPrimitive.Root className="branch-picker">
            <BranchPickerPrimitive.Previous>‹</BranchPickerPrimitive.Previous>
            <BranchPickerPrimitive.Number />
            <span>/</span>
            <BranchPickerPrimitive.Count />
            <BranchPickerPrimitive.Next>›</BranchPickerPrimitive.Next>
          </BranchPickerPrimitive.Root>
        </div>
      </div>
    </MessagePrimitive.Root>
  );
}

function Welcome() {
  return (
    <div className="welcome">
      <h2>What should the factory build?</h2>
      <p>
        Ask for an app, iterate on it, or check on a running build. The
        assistant uses the same MCP tools as external agents.
      </p>
      <div className="suggestions">
        <ThreadPrimitive.Suggestion
          prompt="Build a landing page for a coffee shop with opening hours and a contact section."
          send
        >
          Coffee shop landing page
        </ThreadPrimitive.Suggestion>
        <ThreadPrimitive.Suggestion
          prompt="Show me the projects and the latest attempt for each one."
          send
        >
          Check project status
        </ThreadPrimitive.Suggestion>
      </div>
    </div>
  );
}

function ThreadViewport() {
  const running = useAuiState((state) => state.thread.isRunning);
  return (
    <ThreadPrimitive.Viewport
      className="viewport"
      turnAnchor="top"
      role="log"
      aria-live="polite"
      aria-busy={running}
    >
      <AuiIf condition={(state) => state.thread.isEmpty}>
        <Welcome />
      </AuiIf>
      <ThreadPrimitive.Messages>
        {({ message }) => {
          if (message.composer.isEditing) return <EditMessage />;
          return message.role === "user" ? (
            <UserMessage />
          ) : (
            <AssistantMessage />
          );
        }}
      </ThreadPrimitive.Messages>
      <ThreadPrimitive.ScrollToBottom className="scroll-bottom">
        Jump to latest
      </ThreadPrimitive.ScrollToBottom>
      <ThreadPrimitive.ViewportFooter className="footer">
        <AuiIf condition={(state) => state.thread.isRunning}>
          <p className="run-status" role="status">
            Working…
          </p>
        </AuiIf>
        <ComposerPrimitive.Root className="composer">
          <ComposerPrimitive.Queue>
            {() => (
              <div className="queue-item">
                <QueueItemPrimitive.Text />
                <QueueItemPrimitive.Steer>Run now</QueueItemPrimitive.Steer>
                <QueueItemPrimitive.Remove>Remove</QueueItemPrimitive.Remove>
              </div>
            )}
          </ComposerPrimitive.Queue>
          <ComposerPrimitive.Input
            className="composer-input"
            placeholder="Describe the app or the change…"
            rows={2}
            unstable_insertNewlineOnTouchEnter
          />
          <div className="composer-actions">
            <ComposerPrimitive.Cancel className="stop">
              Stop
            </ComposerPrimitive.Cancel>
            <ComposerPrimitive.Send className="send">
              Send
            </ComposerPrimitive.Send>
          </div>
        </ComposerPrimitive.Root>
      </ThreadPrimitive.ViewportFooter>
    </ThreadPrimitive.Viewport>
  );
}


function ThreadListItem() {
  const aui = useAui();
  const item = useAuiState((state) => state.threadListItem);
  const [renaming, setRenaming] = useState(false);
  const [draft, setDraft] = useState("");

  const title = item.title ?? "New conversation";
  return (
    <ThreadListItemPrimitive.Root className="thread-item">
      <ThreadListItemPrimitive.Trigger className="thread-trigger">
        <ThreadListItemPrimitive.Title />
      </ThreadListItemPrimitive.Trigger>
      {renaming ? (
        <form
          className="rename"
          onSubmit={(event) => {
            event.preventDefault();
            void aui.threads.item({ id: item.id }).rename(draft);
            setRenaming(false);
          }}
        >
          <input
            aria-label="Conversation title"
            value={draft}
            onChange={(event) => setDraft(event.target.value)}
          />
          <button type="submit">Save</button>
          <button type="button" onClick={() => setRenaming(false)}>
            Cancel
          </button>
        </form>
      ) : (
        <>
          <button
            type="button"
            onClick={() => {
              setDraft(title);
              setRenaming(true);
            }}
          >
            Rename
          </button>
          <ThreadListItemPrimitive.Delete>Delete</ThreadListItemPrimitive.Delete>
        </>
      )}
    </ThreadListItemPrimitive.Root>
  );
}

export function ChatPage({ onDiscoveryChanged }: { onDiscoveryChanged?: () => void }) {
  const { projectId } = useShell();
  const adapter = useThreadListAdapter(projectId);
  const runtime = useRemoteThreadListRuntime({
    adapter,
    runtimeHook: useFactoryRuntime,
  });

  return (
    <DiscoveryChangeContext.Provider value={onDiscoveryChanged ?? null}>
      <AssistantRuntimeProvider runtime={runtime}>
        <div className="chat-page">
          <ThreadListPrimitive.Root className="thread-bar">
            <ThreadListPrimitive.New>New</ThreadListPrimitive.New>
            <ThreadListPrimitive.Items components={{ ThreadListItem }} />
          </ThreadListPrimitive.Root>
          <ThreadPrimitive.Root className="thread">
            <ThreadViewport />
          </ThreadPrimitive.Root>
        </div>
      </AssistantRuntimeProvider>
    </DiscoveryChangeContext.Provider>
  );
}
