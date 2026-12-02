import {
  Component,
  createContext,
  useCallback,
  useContext,
  useEffect,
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
  ThreadPrimitive,
  useAuiState,
} from "@assistant-ui/react";
import { MarkdownTextPrimitive } from "@assistant-ui/react-markdown";
import { requireOk } from "./auth";
import { useFactoryRuntime } from "./runtime";
import { ProjectSidebar } from "./ProjectSidebar";
import {
  createProject,
  deleteProject,
  listProjects,
  renameProject,
  type Project,
} from "./projects";

const STORAGE_KEY = "workbench.project";

function storedProjectId(): string {
  try {
    return localStorage.getItem(STORAGE_KEY) ?? "";
  } catch {
    return "";
  }
}

type Identity = {
  authenticated: boolean;
  mode?: string;
  subject?: string;
  username?: string;
  email?: string | null;
  display_name?: string | null;
  groups?: string[];
};

type LogLine = { at: string; message: string };

export type Attempt = {
  id: string;
  project_id: string;
  prompt: string;
  stage: string;
  logs: LogLine[];
  error?: string | null;
  deployment?: { url: string; adapter: string; target: string } | null;
};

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

const ScopeContext = createContext<{
  selectProject: (project: Project) => void;
}>({ selectProject: () => {} });

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

function isProject(value: unknown): value is Project {
  return (
    isRecord(value) &&
    typeof value.id === "string" &&
    typeof value.slug === "string" &&
    typeof value.name === "string" &&
    typeof value.url === "string" &&
    typeof value.repository_url === "string"
  );
}

function isAttempt(value: unknown): value is Attempt {
  return (
    isRecord(value) &&
    typeof value.id === "string" &&
    typeof value.project_id === "string" &&
    typeof value.prompt === "string" &&
    typeof value.stage === "string" &&
    Array.isArray(value.logs)
  );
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
  return (
    <Card title={`Project ${project.slug}`}>
      <div className="card-meta">
        <span>{project.name}</span>
        <ProjectLink project={project} />
      </div>
      <a
        className="subtle"
        href={project.repository_url}
        target="_blank"
        rel="noreferrer"
      >
        repository
      </a>
    </Card>
  );
}

function AttemptCard({ attempt }: { attempt: Attempt }) {
  return (
    <Card title={`Attempt ${attempt.stage}`} tone={attempt.stage}>
      <p className="prompt">{attempt.prompt}</p>
      {attempt.error ? <p className="failure">{attempt.error}</p> : null}
      {attempt.deployment ? (
        <a
          className="deploy-link"
          href={attempt.deployment.url}
          target="_blank"
          rel="noreferrer"
        >
          Open deployment
        </a>
      ) : null}
      <details>
        <summary>Logs ({attempt.logs.length})</summary>
        <pre>
          {attempt.logs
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
  const { selectProject } = useContext(ScopeContext);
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
            <li key={project.id}>
              <span className="slug">{project.slug}</span>
              <ProjectLink project={project} />
            </li>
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
            <li key={attempt.id}>
              <span className={`stage ${attempt.stage}`}>{attempt.stage}</span>
              <span className="attempt-prompt">{attempt.prompt}</span>
            </li>
          ))}
        </ul>
      )}
    </Card>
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
        <Tool {...props} />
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
  },
  Fallback: safeTool("tool", ToolFallback),
};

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

export default function App() {
  const [projects, setProjects] = useState<Project[]>([]);
  const [projectsLoaded, setProjectsLoaded] = useState(false);
  const [projectsError, setProjectsError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [projectId, setProjectId] = useState(storedProjectId);
  const [identity, setIdentity] = useState<Identity | null>(null);
  const runtime = useFactoryRuntime(projectId || null);

  const refreshProjects = useCallback(async () => {
    try {
      setProjects(await listProjects());
      setProjectsError(null);
    } catch (error) {
      setProjectsError(
        error instanceof Error ? error.message : "failed to load projects",
      );
    } finally {
      setProjectsLoaded(true);
    }
  }, []);

  useEffect(() => {
    void refreshProjects();
  }, [refreshProjects]);

  useEffect(() => {
    try {
      if (projectId) {
        localStorage.setItem(STORAGE_KEY, projectId);
      } else {
        localStorage.removeItem(STORAGE_KEY);
      }
    } catch {
      // Storage can be unavailable; selection still works for this session.
    }
  }, [projectId]);

  useEffect(() => {
    if (!projectsLoaded) return;
    if (projectId && !projects.some((project) => project.id === projectId)) {
      setProjectId("");
    }
  }, [projectId, projects, projectsLoaded]);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const response = requireOk(await fetch("/auth/me"));
        if (!response.ok) return;
        const me = (await response.json()) as Identity;
        if (!cancelled) setIdentity(me);
      } catch {
        // A 401 is already redirecting to login; other failures keep the
        // console usable with the local/anonymous label.
      }
    })();
    return () => {
      cancelled = true;
    };
  }, []);

  const run = useCallback(async (action: () => Promise<void>) => {
    setBusy(true);
    setProjectsError(null);
    try {
      await action();
    } catch (error) {
      setProjectsError(
        error instanceof Error ? error.message : "the request failed",
      );
    } finally {
      setBusy(false);
    }
  }, []);

  const handleCreate = (name: string) =>
    run(async () => {
      const project = await createProject(name);
      await refreshProjects();
      setProjectId(project.id);
    });

  const handleRename = (id: string, name: string) =>
    run(async () => {
      await renameProject(id, name);
      await refreshProjects();
    });

  const handleDelete = (id: string) =>
    run(async () => {
      await deleteProject(id);
      await refreshProjects();
      setProjectId((current) => (current === id ? "" : current));
    });

  const selectProject = useCallback((project: Project) => {
    setProjects((current) =>
      current.some((item) => item.id === project.id)
        ? current
        : [project, ...current],
    );
    setProjectId(project.id);
  }, []);

  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <ScopeContext.Provider value={{ selectProject }}>
        <div className="app">
          <header>
            <div className="brand">
              <h1>workbench</h1>
              <p>
                Software factory. One conversation, one repository, one URL.
              </p>
            </div>
            <a
              className="api-hint"
              href="/openapi.json"
              target="_blank"
              rel="noreferrer"
            >
              OpenAPI
            </a>
            <span className="account" title={identity?.email ?? undefined}>
              {identity?.authenticated ? (
                <>
                  <span className="account-name">
                    {identity.display_name || identity.username}
                  </span>
                  <a className="account-link" href="/auth/logout">
                    log out
                  </a>
                </>
              ) : (
                <span className="account-name muted">local</span>
              )}
            </span>
          </header>

          <div className="layout">
            <ProjectSidebar
              projects={projects}
              activeId={projectId}
              busy={busy}
              error={projectsError}
              onSelect={setProjectId}
              onCreate={handleCreate}
              onRename={handleRename}
              onDelete={handleDelete}
              onDismissError={() => setProjectsError(null)}
            />

            <main>
              <ThreadPrimitive.Root className="thread">
                <ThreadViewport />
              </ThreadPrimitive.Root>
            </main>
          </div>
        </div>
      </ScopeContext.Provider>
    </AssistantRuntimeProvider>
  );
}
