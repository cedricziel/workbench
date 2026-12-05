import {
  useEffect,
  useState,
  type MouseEvent as ReactMouseEvent,
} from "react";
import type { Attempt } from "./attempts";
import { AppButton } from "./applink";
import {
  AttemptDuration,
  AttemptRows,
  EmptyAttempts,
  ErrorPanel,
  LiveLog,
  RowsSkeleton,
  shortId,
  StageTimeline,
  StatusBadge,
} from "./AttemptViews";
import { startWorkItem } from "./board";
import { useLiveProjects } from "./live";
import {
  getAttempt,
  listProjectAttempts,
  submitAttempt,
  type Project,
} from "./projects";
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

/**
 * A short cause for the error panel. The raw failure can carry a provider
 * body, JSON or a URL, so it goes to the console and never to the page.
 */
function causeOf(failure: unknown, what: string): string {
  console.error(`attempts: failed to load ${what}`, failure);
  return failure instanceof TypeError
    ? "The console couldn't reach the server."
    : "The server couldn't answer the request.";
}

/** Server refusals worth a sentence of our own, keyed by the exact server message. */
const REFUSED: Record<string, string> = {
  "work item already has an active attempt":
    "The retry was not submitted: this card already has an attempt running. Retry once it finishes.",
};

/**
 * The panel note for a refused or failed retry. A network failure is worth
 * retrying, a refusal we recognise gets its own sentence, and anything else
 * carries the server's own reason.
 */
function retryNoteOf(failure: unknown): string {
  const unsent = "The retry was not submitted. Try again in a moment.";
  if (failure instanceof TypeError) return unsent;
  const message =
    failure instanceof Error && failure.message ? failure.message : "";
  const known = REFUSED[message];
  return known ?? (message || unsent);
}

function navigateTo(href: string) {
  window.history.pushState({}, "", href);
  window.dispatchEvent(new PopStateEvent("popstate"));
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
  navigateTo(href);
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
  const [failure, setFailure] = useState<string | null>(null);
  const [retries, setRetries] = useState(0);

  useEffect(() => {
    let cancelled = false;
    setAttempts([]);
    setLoaded(false);
    setFailure(null);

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
      .catch((error) => {
        if (cancelled) return;
        setFailure(causeOf(error, "the attempts"));
        setLoaded(true);
      });

    return () => {
      cancelled = true;
      unsubscribe();
    };
  }, [project.id, subscribe, retries]);

  const deployed = attempts.some(
    (attempt) => attempt.stage === "deployed" || attempt.deployment,
  );

  return (
    <>
      <div className="page-head">
        <div>
          <h2>Attempts</h2>
          <p className="muted">
            {project.name} · newest first, updated live.
          </p>
        </div>
        <AppButton url={project.url} deployed={deployed} />
      </div>

      {failure ? (
        <ErrorPanel
          headline="Couldn't load attempts."
          cause={failure}
          action={
            <button
              type="button"
              className="btn secondary"
              onClick={() => setRetries((count) => count + 1)}
            >
              Retry
            </button>
          }
        />
      ) : !loaded && attempts.length === 0 ? (
        <RowsSkeleton count={3} label="Loading attempts" />
      ) : attempts.length === 0 ? (
        <EmptyAttempts chatHref={`/projects/${project.slug}/chat`} />
      ) : (
        <AttemptRows
          attempts={attempts}
          detailHref={(attempt) =>
            `/projects/${project.slug}/attempts/${attempt.id}`
          }
        />
      )}
    </>
  );
}

/** Credential-shaped tokens: vendor-prefixed keys, bearer tokens, long opaque secrets. */
const CREDENTIAL =
  /\b(?:[Bb]earer\s+\S+|(?:sk|pk|rk)-[\w-]{6,}|gh[pousr]_\w{10,}|xox[a-z]-[\w-]{6,}|AKIA[0-9A-Z]{12,})|(?<![\w+/=-])(?=[\w+/=-]*\d)(?=[\w+/=-]*[a-z])(?=[\w+/=-]*[A-Z])[\w+/=-]{24,}/g;

/**
 * One short line of an attempt error for the headline. The raw text can carry
 * a provider response body, so external URLs and credential-shaped tokens are
 * removed, everything from the first JSON object, array or key onward is
 * dropped, and the prose that precedes them is capped.
 */
function headlineOf(error: string, max = 140): string {
  const scrubbed = (error.trim().split("\n")[0] ?? "")
    .replace(/(?:https?:\/\/|www\.)\S*/gi, "")
    .replace(CREDENTIAL, "");
  const body = scrubbed.search(/[{[]|"[^"\s]*"\s*:/);
  const line = (body < 0 ? scrubbed : scrubbed.slice(0, body))
    .replace(/[{}[\]]/g, "")
    .replace(/\s+/g, " ")
    .trim();
  return line.length > max ? `${line.slice(0, max - 1)}…` : line;
}

function BuildFailure({
  error,
  note,
  onRetry,
}: {
  error?: string | null;
  note: string | null;
  onRetry: () => void;
}) {
  useEffect(() => {
    if (error) console.error("attempts: attempt failed", error);
  }, [error]);
  const reason = error ? headlineOf(error) : "";
  return (
    <ErrorPanel
      headline={reason ? `Build failed: ${reason}` : "Build failed."}
      cause="The full output is in the log below."
      note={note}
      action={
        <button
          type="button"
          className="btn secondary"
          onClick={onRetry}
        >
          Retry attempt
        </button>
      }
    />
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
  const [failure, setFailure] = useState<string | null>(null);
  const [retries, setRetries] = useState(0);
  const [retrying, setRetrying] = useState(false);
  const [retryNote, setRetryNote] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    setAttempt(null);
    setFailure(null);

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
          setFailure(`It does not belong to ${project.name}.`);
          return;
        }
        setAttempt((current) => newer(current ?? undefined, fetched));
      })
      .catch((error) => {
        if (!cancelled) setFailure(causeOf(error, "the attempt"));
      });

    return () => {
      cancelled = true;
      unsubscribe();
    };
  }, [attemptId, project.id, project.name, subscribe, retries]);

  const back = (
    <a className="back-link" href={`/projects/${project.slug}/attempts`}>
      ← all attempts
    </a>
  );

  if (failure) {
    return (
      <>
        {back}
        <ErrorPanel
          headline="Couldn't load this attempt."
          cause={failure}
          action={
            <button
              type="button"
              className="btn secondary"
              onClick={() => setRetries((count) => count + 1)}
            >
              Retry
            </button>
          }
        />
      </>
    );
  }
  if (!attempt) {
    return (
      <>
        {back}
        <RowsSkeleton count={1} label="Loading the attempt" />
      </>
    );
  }

  const retryAttempt = () => {
    if (retrying) return;
    setRetrying(true);
    setRetryNote(null);
    const resubmit = attempt.work_item_id
      ? startWorkItem(project.id, attempt.work_item_id)
      : submitAttempt(project.id, attempt.prompt);
    resubmit
      .then((fresh) =>
        navigateTo(`/projects/${project.slug}/attempts/${fresh.id}`),
      )
      .catch((error) => {
        console.error("attempts: failed to resubmit the attempt", error);
        setRetryNote(retryNoteOf(error));
      })
      .finally(() => setRetrying(false));
  };

  return (
    <>
      <div className="page-head">
        {back}
        <AppButton url={project.url} deployed />
      </div>

      <div className="detail-head">
        <p className="eyebrow">
          ATTEMPT #{shortId(attempt.id)} · {attempt.stage.toUpperCase()}
        </p>
        <h2>{attempt.prompt}</h2>
        <p className="sub">
          <StatusBadge stage={attempt.stage} />
          <span>{project.name}</span>
          <span>
            Submitted {new Date(attempt.created_at ?? "").toLocaleString()}
          </span>
          <AttemptDuration attempt={attempt} />
          {attempt.deployment ? (
            <span>deployed via {attempt.deployment.adapter}</span>
          ) : null}
        </p>
        {attempt.deployment ? (
          <p className="detail-actions">
            <a
              className="btn secondary"
              href={attempt.deployment.url}
              target="_blank"
              rel="noreferrer"
            >
              open deployment
            </a>
          </p>
        ) : null}
      </div>

      <StageTimeline stage={attempt.stage} />

      {attempt.stage === "failed" ? (
        <BuildFailure
          error={attempt.error}
          note={retryNote}
          onRetry={retryAttempt}
        />
      ) : null}

      <h3 className="section-title">Log</h3>
      {attempt.logs.length === 0 ? (
        <p className="log-empty">No log lines yet.</p>
      ) : (
        <LiveLog logs={attempt.logs} failure={attempt.error} />
      )}
    </>
  );
}
