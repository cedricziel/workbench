import {
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import type { Attempt, LogLine } from "./attempts";

export function isTerminal(attempt: Attempt): boolean {
  return attempt.stage === "deployed" || attempt.stage === "failed";
}

/** Milliseconds between submission and the last update, if both are known. */
export function attemptDurationMs(attempt: Attempt): number | null {
  const start = Date.parse(attempt.created_at ?? "");
  const end = Date.parse(attempt.updated_at ?? "");
  if (Number.isNaN(start) || Number.isNaN(end)) return null;
  return Math.max(0, end - start);
}

/** `45s`, `3m 12s`, `1h 5m`. */
export function formatDuration(ms: number): string {
  const total = Math.round(ms / 1000);
  if (total < 60) return `${total}s`;
  const minutes = Math.floor(total / 60);
  if (minutes < 60) return `${minutes}m ${total % 60}s`;
  return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
}

export function AttemptDuration({ attempt }: { attempt: Attempt }) {
  const ms = attemptDurationMs(attempt);
  if (ms === null) return null;
  return (
    <span className="muted">
      {isTerminal(attempt) ? "took" : "elapsed"} {formatDuration(ms)}
    </span>
  );
}

export function AttemptLog({
  logs,
  className,
}: {
  logs: LogLine[];
  className?: string;
}) {
  return (
    <pre className={className}>
      {logs
        .map(
          (line) =>
            `${new Date(line.at).toLocaleTimeString()}  ${line.message}`,
        )
        .join("\n")}
    </pre>
  );
}

export function AttemptList({
  attempts,
  detailHref,
  showDuration = false,
}: {
  attempts: Attempt[];
  /** Adds a link from each row to the attempt's own page. */
  detailHref?: (attempt: Attempt) => string;
  showDuration?: boolean;
}) {
  return (
    <ul className="attempt-list">
      {attempts.map((attempt) => (
        <li key={attempt.id}>
          <span className={`stage-badge ${attempt.stage}`}>
            {stageLabel(attempt.stage)}
          </span>
          <span className="muted">
            {new Date(attempt.created_at ?? "").toLocaleString()}
          </span>
          {showDuration ? <AttemptDuration attempt={attempt} /> : null}
          {attempt.error ? <p className="failure">{attempt.error}</p> : null}
          <details>
            <summary>logs ({attempt.logs.length})</summary>
            <AttemptLog logs={attempt.logs} />
          </details>
          {attempt.deployment ? (
            <a href={attempt.deployment.url} target="_blank" rel="noreferrer">
              open deployment
            </a>
          ) : null}
          {detailHref ? (
            <a className="attempt-detail-link" href={detailHref(attempt)}>
              details
            </a>
          ) : null}
        </li>
      ))}
    </ul>
  );
}

export type StageRole = "queued" | "running" | "failed" | "deployed";

const STAGE_LABELS: Record<string, string> = {
  awaiting_spec: "Waiting for spec review",
  awaiting_preview: "Waiting for preview review",
  awaiting_operator_review: "Waiting for operator review",
  awaiting_promote: "Waiting for promotion",
};

export function stageLabel(stage: string): string {
  return STAGE_LABELS[stage] ?? stage;
}

const STAGE_ROLES: Record<string, StageRole> = {
  queued: "queued",
  specifying: "running",
  generating: "running",
  building: "running",
  deploying: "running",
  deployed: "deployed",
  failed: "failed",
  cancelled: "queued",
};

export function stageRole(stage: string): StageRole {
  return STAGE_ROLES[stage] ?? "queued";
}

export function StatusBadge({ stage }: { stage: string }) {
  return <span className={`badge ${stageRole(stage)}`}>{stageLabel(stage)}</span>;
}

/** First eight characters of the id, the short form shown in rows and eyebrows. */
export function shortId(id: string): string {
  return id.slice(0, 8);
}

export function AttemptRows({
  attempts,
  detailHref,
}: {
  attempts: Attempt[];
  detailHref: (attempt: Attempt) => string;
}) {
  return (
    <div className="panel">
      <ul className="rows">
        {attempts.map((attempt) => (
          <li key={attempt.id}>
            <a className="row" href={detailHref(attempt)}>
              <span className="row-stage">
                <StatusBadge stage={attempt.stage} />
              </span>
              <span className="what">
                <p className="p">{attempt.prompt}</p>
                <p className="row-meta">
                  {[
                    `#${shortId(attempt.id)}`,
                    attempt.deployment?.adapter,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                </p>
              </span>
              <span className="when">
                {new Date(attempt.created_at ?? "").toLocaleString()}
              </span>
            </a>
          </li>
        ))}
      </ul>
    </div>
  );
}

/**
 * Placeholder rows built from the real row structure, so their box (padding,
 * divider, stacked layout) is the row's own and cannot drift from it.
 */
export function RowsSkeleton({
  count,
  label,
}: {
  count: number;
  label: string;
}) {
  return (
    <div className="skeleton" role="status" aria-busy="true" aria-label={label}>
      <div className="panel" aria-hidden="true">
        <ul className="rows">
          {Array.from({ length: count }, (_, index) => (
            <li key={index}>
              <div className="row skeleton-row">
                <span className="row-stage">
                  <span className="badge bar">&nbsp;</span>
                </span>
                <span className="what">
                  <p className="p bar">&nbsp;</p>
                  <p className="row-meta bar">&nbsp;</p>
                </span>
                <span className="when">
                  <span className="bar">&nbsp;</span>
                </span>
              </div>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}

export function EmptyAttempts({ chatHref }: { chatHref: string }) {
  return (
    <div className="panel state-empty">
      <svg
        viewBox="0 0 20 20"
        fill="none"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
        aria-hidden="true"
      >
        <circle cx="10" cy="10" r="7.25" />
        <path d="M10 6v4l2.5 2.5" />
      </svg>
      <p className="headline">No attempts yet.</p>
      <p className="help">
        Send a prompt in Chat, or call submit_attempt over MCP.
      </p>
      <a className="btn primary" href={chatHref}>
        Open Chat
      </a>
    </div>
  );
}

export function ErrorPanel({
  headline,
  cause,
  action,
  note,
}: {
  headline: string;
  cause: string;
  action: ReactNode;
  note?: string | null;
}) {
  return (
    <div className="error-panel" role="alert">
      <p className="headline">{headline}</p>
      <p className="cause">{cause}</p>
      {note ? <p className="inline-note">{note}</p> : null}
      {action}
    </div>
  );
}

const TIMELINE = ["queued", "generating", "building", "deploying", "deployed"];

export function StageTimeline({ stage }: { stage: string }) {
  const waitingLabel = STAGE_LABELS[stage];
  const index = TIMELINE.indexOf(stage);
  const steps = TIMELINE.map((name, position) => ({
    name,
    state:
      waitingLabel
        ? name === "queued" ||
          (stage !== "awaiting_spec" && name !== "deployed")
          ? "done"
          : "pending"
        : index < 0
        ? "pending"
        : stage === "deployed" || position < index
          ? "done"
          : position === index
            ? "current"
            : "pending",
  }));
  // A failed or cancelled attempt does not record how far it got, so the
  // outcome closes the line instead of guessing a stage.
  if (index < 0) {
    steps.push({
      name: waitingLabel ?? stageLabel(stage),
      state: stage === "failed" ? "failed" : "current",
    });
  }
  return (
    <ol className="timeline" role="list" aria-label="Stage timeline">
      {steps.map((step) => (
        <li
          key={step.name}
          className={`step ${step.state === "pending" ? "" : step.state}`}
          aria-current={step.state === "current" ? "step" : undefined}
        >
          <span className="label">{step.name}</span>
        </li>
      ))}
    </ol>
  );
}

const AT_BOTTOM_SLACK_PX = 8;

function isErrorLine(line: LogLine, failure?: string | null): boolean {
  return (
    (failure != null && line.message === failure) ||
    /\b(error|failed)\b/i.test(line.message)
  );
}

/**
 * The attempt log in mono type. New lines scroll into view only while the
 * reader is already at the bottom; otherwise a chip offers the jump.
 */
export function LiveLog({
  logs,
  failure,
}: {
  logs: LogLine[];
  failure?: string | null;
}) {
  const ref = useRef<HTMLPreElement>(null);
  const pinned = useRef(true);
  const [behind, setBehind] = useState(false);

  const measure = () => {
    const el = ref.current;
    if (!el) return;
    const atBottom =
      el.scrollHeight - el.scrollTop - el.clientHeight <= AT_BOTTOM_SLACK_PX;
    pinned.current = atBottom;
    setBehind(!atBottom);
  };

  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    if (pinned.current) {
      el.scrollTop = el.scrollHeight;
    } else {
      setBehind(true);
    }
  }, [logs.length]);

  const jump = () => {
    const el = ref.current;
    if (!el) return;
    el.scrollTop = el.scrollHeight;
    pinned.current = true;
    setBehind(false);
  };

  return (
    <div className="log-wrap">
      <pre className="log" ref={ref} onScroll={measure}>
        {logs.map((line, index) => (
          <span key={`${line.at}-${index}`}>
            {index > 0 ? "\n" : null}
            <span className="ts">{new Date(line.at).toLocaleTimeString()}</span>
            {"  "}
            <span className={isErrorLine(line, failure) ? "err" : undefined}>
              {line.message}
            </span>
          </span>
        ))}
      </pre>
      {behind ? (
        <button type="button" className="log-latest" onClick={jump}>
          Jump to latest
        </button>
      ) : null}
    </div>
  );
}
