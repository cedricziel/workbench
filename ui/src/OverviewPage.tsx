import { useCallback, useEffect, useRef, useState } from "react";
import { getOverview, type Overview } from "./board";
import { useLiveProjects } from "./live";
import type { Project } from "./projects";
import { useShell } from "./shell";

export function OverviewPage({
  onOpenBoard,
}: {
  onOpenBoard: (project: Project) => void;
}) {
  const { projects, selectProject } = useShell();
  const { subscribe } = useLiveProjects();
  const [overview, setOverview] = useState<Overview | null>(null);
  const [error, setError] = useState<string | null>(null);
  const timer = useRef<number | null>(null);

  const load = useCallback(async () => {
    try {
      setOverview(await getOverview());
      setError(null);
    } catch (failure) {
      setError(
        failure instanceof Error ? failure.message : "failed to load overview",
      );
    }
  }, []);

  const schedule = useCallback(() => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    timer.current = window.setTimeout(() => {
      timer.current = null;
      void load();
    }, 300);
  }, [load]);

  useEffect(() => {
    void load();
    return () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    };
  }, [load]);

  useEffect(
    () =>
      subscribe((event) => {
        if (event.type !== "deployment.activated") schedule();
      }),
    [schedule, subscribe],
  );

  const open = (id: string) => {
    const project = projects.find((item) => item.id === id);
    if (project) {
      selectProject(project);
      onOpenBoard(project);
    }
  };

  if (error && !overview) {
    return (
      <div className="page">
        <p className="banner">{error}</p>
      </div>
    );
  }

  if (!overview) {
    return (
      <div className="page">
        <p className="muted">Loading the overview…</p>
      </div>
    );
  }

  return (
    <div className="page overview-page">
      <div className="page-head">
        <div>
          <h2>Overview</h2>
          <p className="muted">
            What the factory is working on, across projects.
          </p>
        </div>
        <button type="button" className="ghost" onClick={() => void load()}>
          refresh
        </button>
      </div>

      {error ? <p className="banner">{error}</p> : null}

      {overview.projects.length === 0 ? (
        <div className="empty">
          <h3>No projects yet</h3>
          <p>Create one from the sidebar, or ask the assistant in Chat.</p>
        </div>
      ) : (
        <div className="overview-grid">
          {overview.projects.map((project) => (
            <button
              key={project.id}
              type="button"
              className="overview-card"
              onClick={() => open(project.id)}
            >
              <div className="overview-head">
                <span className="overview-name">{project.name}</span>
                <span className="slug">{project.slug}</span>
              </div>
              <div className="counts">
                {project.stages.map((stage) => (
                  <span key={stage.stage_id} className="count">
                    {stage.name}
                    <strong>{stage.count}</strong>
                  </span>
                ))}
              </div>
              <div className="overview-foot">
                <span className={project.running > 0 ? "running" : "muted"}>
                  {project.running} running
                </span>
                <span
                  className={
                    project.needs_attention > 0 ? "attention" : "muted"
                  }
                >
                  {project.needs_attention} need attention
                </span>
                <a
                  href={project.url}
                  target="_blank"
                  rel="noreferrer"
                  onClick={(event) => event.stopPropagation()}
                >
                  open app
                </a>
              </div>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
