import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  answerDecision,
  answerDecisions,
  getDecisionHistory,
  getDecisionInbox,
  type BulkFailure,
  type DecisionHistory,
  type DecisionInboxItem,
} from "./decisions";
import { useShell } from "./shell";

type Inbox = Awaited<ReturnType<typeof getDecisionInbox>>;
const blockingOrder = ["blocks-work", "blocks-release", "informational"];

function showEvidence(value: unknown): string {
  return typeof value === "string" ? value : JSON.stringify(value, null, 2);
}

export function DecisionInboxPage({
  orgId,
  decisionId,
  onSelectDecision,
  onOpenBoard,
}: {
  orgId: string;
  decisionId: string | null;
  onSelectDecision: (id: string | null) => void;
  onOpenBoard: (item: DecisionInboxItem) => void;
}) {
  const { projects } = useShell();
  const [inbox, setInbox] = useState<Inbox | null>(null);
  const [history, setHistory] = useState<DecisionHistory | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [failures, setFailures] = useState<BulkFailure[]>([]);
  const [selected, setSelected] = useState<string[]>([]);
  const [answer, setAnswer] = useState("");
  const [customAnswer, setCustomAnswer] = useState(false);
  const [busy, setBusy] = useState(false);
  const requestId = useRef(0);
  const [detailRetry, setDetailRetry] = useState(0);

  const load = useCallback(async () => {
    const id = ++requestId.current;
    if (!orgId) {
      setInbox(null);
      setLoading(false);
      return;
    }
    setLoading(true);
    try {
      const result = await getDecisionInbox(orgId);
      if (requestId.current !== id) return;
      setInbox(result);
      setError(null);
    } catch (failure) {
      if (requestId.current !== id) return;
      const status = (failure as Error & { status?: number }).status;
      setError(
        status === 404
          ? "This organization is unavailable."
          : failure instanceof Error
            ? failure.message
            : "Could not load the decision inbox.",
      );
    } finally {
      if (requestId.current === id) setLoading(false);
    }
  }, [orgId]);

  useEffect(() => {
    setInbox(null);
    setHistory(null);
    setError(null);
    setSelected([]);
    setFailures([]);
    void load();
    return () => {
      requestId.current += 1;
    };
  }, [load]);

  useEffect(() => {
    let active = true;
    setHistory(null);
    setAnswer("");
    setCustomAnswer(false);
    setFailures([]);
    if (orgId && decisionId)
      void getDecisionHistory(orgId, decisionId)
        .then((value) => {
          if (active) {
            setHistory(value);
            setError(null);
          }
        })
        .catch((failure: unknown) => {
          if (active)
            setError(
              (failure as Error & { status?: number }).status === 404
                ? "This decision is unavailable."
                : failure instanceof Error
                  ? failure.message
                  : "Could not load decision history.",
            );
        });
    return () => {
      active = false;
    };
  }, [decisionId, detailRetry, orgId]);

  const items = useMemo(
    () => inbox?.groups.flatMap((group) => group.decisions) ?? [],
    [inbox],
  );
  const eligible = (item: DecisionInboxItem) =>
    item.answer_state === "open" &&
    item.audience === "member" &&
    (item.kind === "wording-drift" || item.kind === "default-applied");
  const submitAnswer = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!history || !answer.trim()) return;
    setBusy(true);
    setError(null);
    try {
      const result = await answerDecision(
        orgId,
        history.decision.id,
        answer.trim(),
      );
      setHistory((current) =>
        current
          ? {
              ...current,
              decision: {
                ...current.decision,
                answer_state: "answered",
                answer: result.answer,
                answered_by: result.subject,
                answered_at: result.created_at,
              },
              events: [
                ...current.events,
                {
                  id: result.id,
                  subject: result.subject,
                  answer: result.answer,
                  resulting_work_item_ids: [],
                  created_at: result.created_at,
                },
              ],
            }
          : current,
      );
      setInbox((current) =>
        current
          ? {
              ...current,
              groups: current.groups.map((group) => ({
                ...group,
                decisions: group.decisions.filter(
                  (item) => item.id !== result.decision_id,
                ),
              })),
              answered_since_last_look: [
                {
                  id: history.decision.id,
                  project_id: history.decision.project_id,
                  project_slug: history.decision.project_slug,
                  project_name: history.decision.project_name,
                  question: history.decision.question,
                  kind: history.decision.kind,
                  answered_by: result.subject,
                  answered_at: result.created_at,
                },
                ...current.answered_since_last_look,
              ],
            }
          : current,
      );
      setAnswer("");
      setCustomAnswer(false);
    } catch (failure) {
      setError(
        failure instanceof Error
          ? failure.message
          : "Could not answer the decision.",
      );
    } finally {
      setBusy(false);
    }
  };
  const bulk = async (kind: "wording-drift" | "default-applied") => {
    const ids = selected.filter((id) =>
      items.some(
        (item) => item.id === id && item.kind === kind && eligible(item),
      ),
    );
    if (!ids.length) return;
    setBusy(true);
    setError(null);
    setFailures([]);
    try {
      const events = await answerDecisions(orgId, ids, kind);
      setInbox((current) =>
        current
          ? {
              ...current,
              groups: current.groups.map((group) => ({
                ...group,
                decisions: group.decisions.filter(
                  (item) => !ids.includes(item.id),
                ),
              })),
              answered_since_last_look: [
                ...events.flatMap((event) => {
                  const item = items.find(
                    (entry) => entry.id === event.decision_id,
                  );
                  return item
                    ? [
                        {
                          id: item.id,
                          project_id: item.project_id,
                          project_slug: item.project_slug,
                          project_name: item.project_name,
                          question: item.question,
                          kind: item.kind,
                          answered_by: event.subject,
                          answered_at: event.created_at,
                        },
                      ]
                    : [];
                }),
                ...current.answered_since_last_look,
              ],
            }
          : current,
      );
      setSelected((current) => current.filter((id) => !ids.includes(id)));
    } catch (failure) {
      const details =
        (failure as Error & { failures?: BulkFailure[] }).failures ?? [];
      setFailures(details);
      setError(
        failure instanceof Error ? failure.message : "Bulk answer failed.",
      );
    } finally {
      setBusy(false);
    }
  };

  const changedAnswers = inbox?.answered_since_last_look ?? [];
  return (
    <div className="page decision-inbox" aria-busy={loading || busy}>
      <div className="page-head">
        <div>
          <h2>Decision Inbox</h2>
          <p className="muted">
            Open decisions across your organization’s live projects.
          </p>
        </div>
        <button
          className="ghost"
          type="button"
          onClick={() => void load()}
          disabled={loading}
        >
          {loading ? "Loading…" : "Refresh inbox"}
        </button>
      </div>
      {error ? (
        <div className="banner" role="alert">
          <span>{error}</span>
          <button
            className="ghost"
            type="button"
            onClick={() =>
              decisionId ? setDetailRetry((value) => value + 1) : void load()
            }
          >
            Retry
          </button>
        </div>
      ) : null}
      {failures.length ? (
        <ul className="decision-failures" aria-label="Bulk answer failures">
          {failures.map((failure) => (
            <li key={failure.id}>
              {failure.id}: {failure.reason}
            </li>
          ))}
        </ul>
      ) : null}
      {!decisionId ? (
        <>
          {changedAnswers.length ? (
            <section className="decision-section">
              <h3>Answered since your last look</h3>
              <ul className="decision-list">
                {changedAnswers.map((item) => (
                  <li key={item.id}>
                    <button
                      className="decision-row"
                      onClick={() => onSelectDecision(item.id)}
                    >
                      <strong>{item.question}</strong>
                      <span>
                        {item.project_name} · answered by {item.answered_by} ·{" "}
                        {new Date(item.answered_at).toLocaleString()}
                      </span>
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          ) : null}
          {loading && !inbox ? (
            <p className="muted">Loading decisions…</p>
          ) : null}
          {inbox && items.length === 0 && !changedAnswers.length ? (
            <div className="empty">
              <h3>All clear</h3>
              <p>There are no open decisions for this organization.</p>
            </div>
          ) : null}
          {blockingOrder.map((blocking) => {
            const groups =
              inbox?.groups.filter((group) => group.blocking === blocking) ??
              [];
            return groups.length ? (
              <section className="decision-section" key={blocking}>
                <h3>{blocking}</h3>
                {groups.map((group) => (
                  <div key={`${blocking}-${group.kind}`}>
                    <h4>{group.kind}</h4>
                    <ul className="decision-list">
                      {group.decisions.map((item) => (
                        <li key={item.id} className="decision-row-wrap">
                          <label className="decision-select">
                            <input
                              type="checkbox"
                              aria-label={`Select ${item.question}`}
                              checked={selected.includes(item.id)}
                              disabled={!eligible(item)}
                              onChange={(event) =>
                                setSelected((current) =>
                                  event.target.checked
                                    ? [...current, item.id]
                                    : current.filter((id) => id !== item.id),
                                )
                              }
                            />
                          </label>
                          <button
                            className="decision-row"
                            onClick={() => onSelectDecision(item.id)}
                          >
                            <strong>{item.question}</strong>
                            <span>
                              {item.project_name} · {item.audience} ·{" "}
                              {item.answer_state}
                              {item.changed ? (
                                <b className="changed-marker">Changed</b>
                              ) : null}
                            </span>
                            {item.default_applied ? (
                              <small>
                                Default applied: {item.default_applied}
                              </small>
                            ) : null}
                          </button>
                        </li>
                      ))}
                    </ul>
                  </div>
                ))}
                {groups.some((group) =>
                  group.decisions.some(
                    (item) =>
                      item.kind === "wording-drift" &&
                      selected.includes(item.id),
                  ),
                ) ? (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void bulk("wording-drift")}
                  >
                    Approve selected wording changes
                  </button>
                ) : null}
                {groups.some((group) =>
                  group.decisions.some(
                    (item) =>
                      item.kind === "default-applied" &&
                      selected.includes(item.id),
                  ),
                ) ? (
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void bulk("default-applied")}
                  >
                    Acknowledge selected defaults
                  </button>
                ) : null}
              </section>
            ) : null;
          })}
        </>
      ) : (
        <>
          {history ? (
            <DecisionDetail
              history={history}
              answer={answer}
              customAnswer={customAnswer}
              setAnswer={setAnswer}
              setCustomAnswer={setCustomAnswer}
              busy={busy}
              onSubmit={submitAnswer}
              onBack={() => onSelectDecision(null)}
              onOpenBoard={() => onOpenBoard(history.decision)}
              projects={projects}
            />
          ) : !error ? (
            <p className="muted">Loading decision…</p>
          ) : null}
        </>
      )}
    </div>
  );
}

function DecisionDetail({
  history,
  answer,
  customAnswer,
  setAnswer,
  setCustomAnswer,
  busy,
  onSubmit,
  onBack,
  onOpenBoard,
  projects,
}: {
  history: DecisionHistory;
  answer: string;
  customAnswer: boolean;
  setAnswer: (value: string) => void;
  setCustomAnswer: (value: boolean) => void;
  busy: boolean;
  onSubmit: (event: React.FormEvent) => void;
  onBack: () => void;
  onOpenBoard: () => void;
  projects: { id: string }[];
}) {
  const decision = history.decision;
  return (
    <article className="decision-detail">
      <button type="button" className="ghost" onClick={onBack}>
        ← Decision Inbox
      </button>
      <div className="page-head">
        <div>
          <h2>{decision.question}</h2>
          <p>
            {decision.project_name} · {decision.kind} · {decision.blocking} ·{" "}
            {decision.audience}
          </p>
        </div>
        <button
          type="button"
          className="ghost"
          onClick={onOpenBoard}
          disabled={
            !projects.some((project) => project.id === decision.project_id)
          }
        >
          Open board item
        </button>
      </div>
      <dl className="meta">
        <dt>Answer state</dt>
        <dd>
          {decision.answer_state}
          {decision.answer ? ` · ${decision.answer}` : ""}
        </dd>
        <dt>Default applied</dt>
        <dd>{decision.default_applied ?? "—"}</dd>
        <dt>Previous decision</dt>
        <dd>{decision.previous_decision_id ?? "—"}</dd>
      </dl>
      <h3>Options</h3>
      {decision.options.length ? (
        <ul>
          {decision.options.map((option) => (
            <li key={option.value}>
              {option.label} <code>{option.value}</code>
            </li>
          ))}
        </ul>
      ) : (
        <p className="muted">No listed options.</p>
      )}
      <h3>Evidence and source attempts</h3>
      {decision.evidence.map((entry, index) => (
        <section
          className="decision-evidence"
          key={`${entry.attempt_id}-${index}`}
        >
          <a
            href={`/projects/${decision.project_slug}/attempts/${entry.attempt_id}`}
          >
            Attempt {entry.attempt_id}
          </a>
          <time>{new Date(entry.created_at).toLocaleString()}</time>
          <pre>{showEvidence(entry.evidence)}</pre>
        </section>
      ))}
      <h3>Affected work</h3>
      {decision.affected_work_items.length ? (
        <ul>
          {decision.affected_work_items.map((item) => (
            <li key={item.id}>
              {item.title} <code>{item.id}</code>
            </li>
          ))}
        </ul>
      ) : (
        <p className="muted">No affected work items.</p>
      )}
      <h3>Answer history</h3>
      {history.events.length ? (
        <ol>
          {history.events.map((event) => (
            <li key={event.id}>
              <strong>{event.answer}</strong> · {event.subject} ·{" "}
              {new Date(event.created_at).toLocaleString()}
            </li>
          ))}
        </ol>
      ) : (
        <p className="muted">No answers recorded.</p>
      )}
      {decision.answer_state === "open" && decision.audience === "member" ? (
        <form className="decision-answer" onSubmit={onSubmit}>
          <h3>Answer this decision</h3>
          {decision.options.map((option) => (
            <label key={option.value}>
              <input
                type="radio"
                name="decision-answer"
                checked={!customAnswer && answer === option.value}
                onChange={() => {
                  setAnswer(option.value);
                  setCustomAnswer(false);
                }}
              />
              {option.label}
            </label>
          ))}
          <label className="field">
            Or enter a free-text answer
            <textarea
              rows={3}
              maxLength={4000}
              value={customAnswer ? answer : ""}
              onChange={(event) => {
                setAnswer(event.target.value);
                setCustomAnswer(true);
              }}
            />
          </label>
          <button type="submit" disabled={busy || !answer.trim()}>
            {busy ? "Saving…" : "Submit answer"}
          </button>
        </form>
      ) : null}
    </article>
  );
}
