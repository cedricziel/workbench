import { useCallback, useEffect, useState, type ReactNode } from "react";
import {
  AuiIf,
  AssistantRuntimeProvider,
  ComposerPrimitive,
  ErrorPrimitive,
  MessagePartPrimitive,
  MessagePrimitive,
  ThreadPrimitive,
} from "@assistant-ui/react";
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

type LogLine = { at: string; message: string };

type Attempt = {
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
};

function TextPart() {
  return (
    <p className="text-part">
      <MessagePartPrimitive.Text />
    </p>
  );
}

function AssistantTextPart() {
  return (
    <p className="text-part">
      <MessagePartPrimitive.Text />
      <MessagePartPrimitive.InProgress>
        <span className="cursor" aria-hidden="true" />
      </MessagePartPrimitive.InProgress>
    </p>
  );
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

function ProjectTool({ toolName, args, result, status }: ToolProps) {
  if (!result) return <RunningCard toolName={toolName} args={args} />;
  return <ProjectCard project={result as Project} />;
}

function ProjectsTool({ toolName, args, result }: ToolProps) {
  if (!result) return <RunningCard toolName={toolName} args={args} />;
  const projects = (result as { items?: Project[] }).items ?? [];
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

function AttemptTool({ toolName, args, result }: ToolProps) {
  if (!result) return <RunningCard toolName={toolName} args={args} />;
  return <AttemptCard attempt={result as Attempt} />;
}

function AttemptsTool({ toolName, args, result }: ToolProps) {
  if (!result) return <RunningCard toolName={toolName} args={args} />;
  const attempts = (result as { items?: Attempt[] }).items ?? [];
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

function ToolFallback({ toolName, args, result }: ToolProps) {
  if (!result) return <RunningCard toolName={toolName} args={args} />;
  return (
    <Card title={toolName}>
      <pre className="args">{JSON.stringify(result, null, 2)}</pre>
    </Card>
  );
}

const toolComponents = {
  by_name: {
    create_project: ProjectTool,
    get_project: ProjectTool,
    list_projects: ProjectsTool,
    submit_attempt: AttemptTool,
    get_attempt: AttemptTool,
    wait_for_attempt: AttemptTool,
    list_attempts: AttemptsTool,
  },
  Fallback: ToolFallback,
};

function UserMessage() {
  return (
    <MessagePrimitive.Root className="message user">
      <div className="bubble">
        <MessagePrimitive.Parts components={{ Text: TextPart }} />
      </div>
    </MessagePrimitive.Root>
  );
}

function AssistantMessage() {
  return (
    <MessagePrimitive.Root className="message assistant">
      <div className="avatar">WB</div>
      <div className="assistant-body">
        <MessagePrimitive.Parts
          components={
            {
              Text: AssistantTextPart,
              tools: toolComponents,
            } as never
          }
        />
        <MessagePrimitive.Error>
          <ErrorPrimitive.Root className="error">
            <ErrorPrimitive.Message />
          </ErrorPrimitive.Root>
        </MessagePrimitive.Error>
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

export default function App() {
  const [projects, setProjects] = useState<Project[]>([]);
  const [projectsLoaded, setProjectsLoaded] = useState(false);
  const [projectsError, setProjectsError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [projectId, setProjectId] = useState(storedProjectId);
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

  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <div className="app">
        <header>
          <div className="brand">
            <h1>workbench</h1>
            <p>Software factory. One conversation, one repository, one URL.</p>
          </div>
          <a className="api-hint" href="/openapi.json" target="_blank" rel="noreferrer">
            OpenAPI
          </a>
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
              <ThreadPrimitive.Viewport className="viewport" turnAnchor="top">
                <AuiIf condition={(state) => state.thread.isEmpty}>
                  <Welcome />
                </AuiIf>
                <ThreadPrimitive.Messages>
                  {({ message }) =>
                    message.role === "user" ? (
                      <UserMessage />
                    ) : (
                      <AssistantMessage />
                    )
                  }
                </ThreadPrimitive.Messages>
                <ThreadPrimitive.ViewportFooter className="footer">
                  <ComposerPrimitive.Root className="composer">
                    <ComposerPrimitive.Input
                      className="composer-input"
                      placeholder="Describe the app or the change…"
                      rows={2}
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
            </ThreadPrimitive.Root>
          </main>
        </div>
      </div>
    </AssistantRuntimeProvider>
  );
}
