import {
  useEffect,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import type { Attempt } from "./attempts";
import { AppLink } from "./applink";
import {
  AttemptDuration,
  AttemptList,
  AttemptLog,
} from "./AttemptViews";
import { useLiveProjects } from "./live";
import { getAttempt, listProjectAttempts, type Project } from "./projects";
import { useShell } from "./shell";

/** The attempt with the later `updated_at`; ties go to `incoming`. */
function newer(current: Attempt | undefined, incoming: Attempt): Attempt {
  if (!current) return incoming;
  return (current.updated_at ?? "") > (incoming.updated_at ?? "")
    ? current
    : incoming;
}

/** Fetched rows merged under rows that live events already delivered. */
function mergeFetched(fetched: Attempt[], live: Attempt[]): Attempt[] {
  const fetchedIds = new Set(fetched.map((attempt) => attempt.id));
  const liveById = new Map(live.map((attempt) => [attempt.id, attempt]));
  return [
    ...live.filter((attempt) => !fetchedIds.has(attempt.id)),
    ...fetched.map((attempt) => newer(liveById.get(attempt.id), attempt)),
  ];
}

function upsert(list: Attempt[], attempt: Attempt): Attempt[] {
  const index = list.findIndex((item) => item.id === attempt.id);
  if (index < 0) return [attempt, ...list];
  const next = [...list];
  next[index] = newer(list[index], attempt);
  return next;
}

function errorText(failure: unknown, fallback: string): string {
  return failure instanceof Error ? failure.message : fallback;
}

/** Keeps in-console links client-side so the live state survives navigation. */
function followInternalLinks(event: ReactMouseEvent<HTMLElement>) {
  if (
    event.defaultPrevented ||
    event.button !== 0 ||
    event.metaKey ||
    event.ctrlKey ||
    event.shiftKey ||
    event.altKey
  ) {
    return;
  }
  const anchor = (event.target as HTMLElement).closest("a");
  const href = anchor?.getAttribute("href");
  if (!anchor || !href?.startsWith("/projects/") || anchor.target) return;
  event.preventDefault();
  window.history.pushState({}, "", href);
  window.dispatchEvent(new PopStateEvent("popstate"));
}

export function AttemptsPage({ attemptId }: { attemptId: string | null }) {
  const { projectId, projects } = useShell();
  const project = projects.find((item) => item.id === projectId);

  return (
    <div className="page attempts-page" onClick={followInternalLinks}>
      {!project ? (
        <p className="muted">Select a project to see its attempts.</p>
      ) : attemptId ? (
        <AttemptDetail project={project} attemptId={attemptId} />
      ) : (
        <AttemptsOverview project={project} />
      )}
    </div>
  );
}

function AttemptsOverview({ project }: { project: Project }) {
  const { subscribe } = useLiveProjects();
  const [attempts, setAttempts] = useState<Attempt[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setAttempts([]);
    setLoaded(false);
    setError(null);

    const unsubscribe = subscribe((event) => {
      if (cancelled) return;
      if (
        (event.type === "attempt.queued" || event.type === "attempt.updated") &&
        event.attempt.project_id === project.id
      ) {
        setAttempts((current) => upsert(current, event.attempt));
      } else if (
        event.type === "deployment.activated" &&
        event.project_id === project.id
      ) {
        getAttempt(event.attempt_id)
          .then((attempt) => {
            if (!cancelled) setAttempts((current) => upsert(current, attempt));
          })
          .catch(() => {
            // The next attempt.updated carries the deployment anyway.
          });
      }
    });

    listProjectAttempts(project.id)
      .then((fetched) => {
        if (cancelled) return;
        setAttempts((current) => mergeFetched(fetched, current));
        setLoaded(true);
      })
      .catch((failure) => {
        if (cancelled) return;
        setError(errorText(failure, "failed to load attempts"));
        setLoaded(true);
      });

    return () => {
      cancelled = true;
      unsubscribe();
    };
  }, [project.id, subscribe]);

  return (
    <>
      <div className="page-head">
        <div>
          <h2>Attempts</h2>
          <p className="muted">
            {project.name} · newest first, updated live.
          </p>
        </div>
        <AppLink url={project.url} />
      </div>

      {error ? (
        <p className="banner" role="alert">
          {error}
        </p>
      ) : !loaded && attempts.length === 0 ? (
        <p className="muted">Loading attempts…</p>
      ) : attempts.length === 0 ? (
        <div className="empty">
          <h3>No attempts yet</h3>
          <p>
            Nothing has been submitted for this project.{" "}
            <a href={`/projects/${project.slug}/board`}>Start one from the board</a>
            .
          </p>
        </div>
      ) : (
        <AttemptList
          attempts={attempts}
          showDuration
          detailHref={(attempt) =>
            `/projects/${project.slug}/attempts/${attempt.id}`
          }
        />
      )}
    </>
  );
}

function AttemptDetail({
  project,
  attemptId,
}: {
  project: Project;
  attemptId: string;
}) {
  const { subscribe } = useLiveProjects();
  const [attempt, setAttempt] = useState<Attempt | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setAttempt(null);
    setError(null);

    const unsubscribe = subscribe((event) => {
      if (cancelled) return;
      if (
        (event.type === "attempt.queued" || event.type === "attempt.updated") &&
        event.attempt.id === attemptId
      ) {
        setAttempt((current) => newer(current ?? undefined, event.attempt));
      } else if (
        event.type === "deployment.activated" &&
        event.attempt_id === attemptId
      ) {
        getAttempt(attemptId)
          .then((fresh) => {
            if (!cancelled) {
              setAttempt((current) => newer(current ?? undefined, fresh));
            }
          })
          .catch(() => {});
      }
    });

    getAttempt(attemptId)
      .then((fetched) => {
        if (cancelled) return;
        if (fetched.project_id !== project.id) {
          setError(`This attempt does not belong to ${project.name}.`);
          return;
        }
        setAttempt((current) => newer(current ?? undefined, fetched));
      })
      .catch((failure) => {
        if (!cancelled) setError(errorText(failure, "failed to load the attempt"));
      });

    return () => {
      cancelled = true;
      unsubscribe();
    };
  }, [attemptId, project.id, project.name, subscribe]);

  const back = (
    <a className="back-link" href={`/projects/${project.slug}/attempts`}>
      ← all attempts
    </a>
  );

  if (error) {
    return (
      <>
        {back}
        <p className="banner" role="alert">
          {error}
        </p>
      </>
    );
  }
  if (!attempt) {
    return (
      <>
        {back}
        <p className="muted">Loading the attempt…</p>
      </>
    );
  }

  return (
    <>
      <div className="page-head">
        <div>
          {back}
          <h2>Attempt</h2>
        </div>
        <AppLink url={project.url} />
      </div>

      <dl className="attempt-meta">
        <dt>Prompt</dt>
        <dd className="attempt-prompt">{attempt.prompt}</dd>
        <dt>Project</dt>
        <dd>{project.name}</dd>
        <dt>Stage</dt>
        <dd>
          <span className={`stage-badge ${attempt.stage}`}>{attempt.stage}</span>
        </dd>
        <dt>Submitted</dt>
        <dd>{new Date(attempt.created_at ?? "").toLocaleString()}</dd>
        <dt>Duration</dt>
        <dd>
          <AttemptDuration attempt={attempt} />
        </dd>
        {attempt.deployment ? (
          <>
            <dt>Deployment</dt>
            <dd>
              <a href={attempt.deployment.url} target="_blank" rel="noreferrer">
                open deployment
              </a>
            </dd>
          </>
        ) : null}
      </dl>

      {attempt.error ? (
        <pre className="attempt-error" role="alert">
          {attempt.error}
        </pre>
      ) : null}

      <h3>Log</h3>
      {attempt.logs.length === 0 ? (
        <p className="muted">No log lines yet.</p>
      ) : (
        <AttemptLog logs={attempt.logs} className="attempt-log" />
      )}
    </>
  );
}
