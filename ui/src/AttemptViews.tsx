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
            {attempt.stage}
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
