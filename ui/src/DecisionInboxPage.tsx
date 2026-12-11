import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  answerDecision,
  answerDecisions,
  getDecisionHistory,
  getDecisionInbox,
  type AnswerEvent,
  type BulkFailure,
  type DecisionHistory,
  type DecisionInboxItem,
} from "./decisions";
import { useShell } from "./shell";
import { GateDecisionControls } from "./GateDecisionControls";
import { listCustomerContacts, type CustomerContact } from "./customers";

type Inbox = Awaited<ReturnType<typeof getDecisionInbox>>;
const blockingOrder = ["blocks-work", "blocks-release", "informational"];
const inboxRequests = new Map<string, Promise<Inbox>>();

function getSharedInbox(orgId: string): Promise<Inbox> {
  const pending = inboxRequests.get(orgId);
  if (pending) return pending;
  const request = getDecisionInbox(orgId).finally(() => {
    if (inboxRequests.get(orgId) === request) inboxRequests.delete(orgId);
  });
  inboxRequests.set(orgId, request);
  return request;
}

function showEvidence(value: unknown): string {
  return typeof value === "string" ? value : JSON.stringify(value, null, 2);
}

function missingField(evidence: DecisionHistory["decision"]["evidence"]): string | null {
  for (const entry of evidence) {
    if (
      typeof entry.evidence === "object" &&
      entry.evidence !== null &&
      "field" in entry.evidence &&
      typeof entry.evidence.field === "string"
    ) {
      return entry.evidence.field;
    }
  }
  return null;
}

export function DecisionInboxPage({
  orgId,
  role,
  decisionId,
  onSelectDecision,
  onOpenBoard,
}: {
  orgId: string;
  role?: string;
  decisionId: string | null;
  onSelectDecision: (id: string | null) => void;
  onOpenBoard: (item: Pick<DecisionInboxItem, "id" | "project_id" | "project_slug">) => void;
}) {
  const { projects } = useShell();
  const [inbox, setInbox] = useState<Inbox | null>(null);
  const [history, setHistory] = useState<DecisionHistory | null>(null);
  const [customerContacts, setCustomerContacts] = useState<CustomerContact[]>([]);
  const [loading, setLoading] = useState(false);
  const [inboxError, setInboxError] = useState<string | null>(null);
  const [detailError, setDetailError] = useState<string | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);
  const [failures, setFailures] = useState<BulkFailure[]>([]);
  const [selected, setSelected] = useState<string[]>([]);
  const [answer, setAnswer] = useState("");
  const [customAnswer, setCustomAnswer] = useState(false);
  const [busy, setBusy] = useState(false);
  const requestId = useRef(0);
  const [detailRetry, setDetailRetry] = useState(0);
  const currentDecisionId = useRef(decisionId);
  const currentOrgId = useRef(orgId);
  currentDecisionId.current = decisionId;
  currentOrgId.current = orgId;

  const load = useCallback(async () => {
    const id = ++requestId.current;
    if (!orgId) {
      setInbox(null);
      setLoading(false);
      return;
    }
    setLoading(true);
    try {
      const result = await getSharedInbox(orgId);
      if (requestId.current !== id) return;
      setInbox(result);
      setInboxError(null);
    } catch (failure) {
      if (requestId.current !== id) return;
      const status = (failure as Error & { status?: number }).status;
      setInboxError(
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
    setInboxError(null);
    setDetailError(null);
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
    setDetailError(null);
    setAnswer("");
    setCustomAnswer(false);
    setFailures([]);
    if (orgId && decisionId) {
      setDetailLoading(true);
      void getDecisionHistory(orgId, decisionId)
        .then((value) => {
          if (active) {
            setHistory(value);
            setDetailError(null);
            if (value.events.some((event) => event.actor_context)) {
              void listCustomerContacts(value.decision.project_id)
                .then((contacts) => {
                  if (active) setCustomerContacts(contacts);
                })
                .catch(() => {
                  if (active) setCustomerContacts([]);
                });
            } else {
              setCustomerContacts([]);
            }
          }
        })
        .catch((failure: unknown) => {
          if (active)
            setDetailError(
              (failure as Error & { status?: number }).status === 404
                ? "This decision is unavailable."
                : failure instanceof Error
                  ? failure.message
                  : "Could not load decision history.",
            );
        })
        .finally(() => {
          if (active) setDetailLoading(false);
        });
    } else {
      setDetailLoading(false);
      setHistory(null);
      setDetailError(null);
    }
    return () => {
      active = false;
    };
  }, [decisionId, detailRetry, orgId]);

  const items = useMemo(
    () => inbox?.groups.flatMap((group) => group.decisions) ?? [],
    [inbox],
  );
  const itemById = useMemo(
    () => new Map(items.map((item) => [item.id, item])),
    [items],
  );
  const eligible = (item: DecisionInboxItem) =>
    item.answer_state === "open" &&
    item.audience === "member" &&
    (item.kind === "wording-drift" || item.kind === "default-applied");
  const submitAnswer = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!history || !answer.trim() || !orgId) return;
    const answeringDecisionId = history.decision.id;
    const answeringOrgId = orgId;
    setBusy(true);
    setDetailError(null);
    try {
      const result = await answerDecision(
        orgId,
        history.decision.id,
        answer.trim(),
      );
      if (
        result.decision_id === answeringDecisionId &&
        currentDecisionId.current === answeringDecisionId &&
        currentOrgId.current === answeringOrgId
      ) {
        setHistory((current) =>
          current?.decision.id === answeringDecisionId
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
      }
    } catch (failure) {
      if (
        currentDecisionId.current === answeringDecisionId &&
        currentOrgId.current === answeringOrgId
      )
        setDetailError(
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
    setInboxError(null);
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
      const status = (failure as Error & { status?: number }).status;
      if (status === 409) {
        const failedIds = new Set(details.map((item) => item.id));
        setSelected((current) => current.filter((id) => !failedIds.has(id)));
      }
      setInboxError(
        failure instanceof Error ? failure.message : "Bulk answer failed.",
      );
    } finally {
      setBusy(false);
    }
  };

  const changedAnswers = inbox?.answered_since_last_look ?? [];
  const selectedCount = selected.length;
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
      {inboxError ? (
        <div className="banner" role="alert">
          <span>{inboxError}</span>
          <button className="ghost" type="button" onClick={() => void load()}>
            Retry inbox
          </button>
        </div>
      ) : null}
      {detailError ? (
        <div className="banner" role="alert">
          <span>{detailError}</span>
          <button
            className="ghost"
            type="button"
            onClick={() => setDetailRetry((value) => value + 1)}
          >
            Retry detail
          </button>
        </div>
      ) : null}
      {failures.length ? (
        <div>
          <ul className="decision-failures" aria-label="Bulk answer failures">
            {failures.map((failure) => (
              <li key={failure.id}>
                {itemById.get(failure.id)?.question ?? failure.id}: {" "}
                {failure.reason}
              </li>
            ))}
          </ul>
          <button type="button" className="ghost" onClick={() => void load()}>
            Refresh inbox
          </button>
        </div>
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
                              disabled={
                                !eligible(item) ||
                                (!selected.includes(item.id) &&
                                  selectedCount >= 50)
                              }
                              onChange={(event) =>
                                setSelected((current) => {
                                  if (event.target.checked) {
                                    if (current.length >= 50) return current;
                                    return [...current, item.id];
                                  }
                                  return current.filter((id) => id !== item.id);
                                })
                              }
                            />
                          </label>
                          <button
                            className="decision-row"
                            onClick={() => onSelectDecision(item.id)}
                          >
                            <strong>{item.question}</strong>
                            {item.gate ? (
                              <small>
                                {item.gate.name} gate · Attempt {item.gate.attempt_id} · {item.gate.attempt_stage ?? "state unavailable"}
                              </small>
                            ) : null}
                            {item.gate && !item.gate.attempt_stage ? (
                              <small>This gate decision has no source attempt.</small>
                            ) : null}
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
              </section>
            ) : null;
          })}
          {selectedCount ? (
            <section className="decision-bulk" aria-label="Selected decisions">
              <p>{selectedCount} of 50 decisions selected.</p>
              {selectedCount >= 50 ? (
                <p>Maximum of 50 decisions can be selected.</p>
              ) : null}
              {selected.some(
                (id) => itemById.get(id)?.kind === "wording-drift",
              ) ? (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void bulk("wording-drift")}
                >
                  Approve all selected wording changes
                </button>
              ) : null}
              {selected.some(
                (id) => itemById.get(id)?.kind === "default-applied",
              ) ? (
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void bulk("default-applied")}
                >
                  Acknowledge all selected defaults
                </button>
              ) : null}
            </section>
          ) : null}
        </>
      ) : (
        <>
          {history ? (
            <DecisionDetail
              history={history}
              customerContacts={customerContacts}
              orgId={orgId}
              role={role}
              answer={answer}
              customAnswer={customAnswer}
              setAnswer={setAnswer}
              setCustomAnswer={setCustomAnswer}
              busy={busy}
              onSubmit={submitAnswer}
              onGateAnswered={() => {
                setDetailRetry((current) => current + 1);
                void load();
              }}
              onBack={() => {
                setDetailError(null);
                onSelectDecision(null);
              }}
              onOpenBoard={() => onOpenBoard(history.decision)}
              projects={projects}
            />
          ) : !orgId ? (
            <div className="empty">
              <h3>Select an organization</h3>
              <p>Choose an organization to view this decision.</p>
            </div>
          ) : detailLoading ? (
            <p className="muted">Loading decision…</p>
          ) : null}
        </>
      )}
    </div>
  );
}

function DecisionDetail({
  history,
  customerContacts,
  orgId,
  role,
  answer,
  customAnswer,
  setAnswer,
  setCustomAnswer,
  busy,
  onSubmit,
  onGateAnswered,
  onBack,
  onOpenBoard,
  projects,
}: {
  history: DecisionHistory;
  customerContacts: CustomerContact[];
  orgId: string;
  role?: string;
  answer: string;
  customAnswer: boolean;
  setAnswer: (value: string) => void;
  setCustomAnswer: (value: boolean) => void;
  busy: boolean;
  onSubmit: (event: React.FormEvent) => void;
  onGateAnswered: () => void;
  onBack: () => void;
  onOpenBoard: () => void;
  projects: { id: string }[];
}) {
  const decision = history.decision;
  const gate = decision.gate?.name ?? null;
  const attemptId = decision.gate?.attempt_id;
  const attemptStage = decision.gate?.attempt_stage;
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
      {decision.kind === "data-gap" ? <p><strong>Missing required field:</strong> {missingField(decision.evidence) ?? "Unknown"}</p> : null}
      {decision.evidence.map((entry, index) => (
        <section
          className="decision-evidence"
          key={`${entry.attempt_id}-${index}`}
        >
          {entry.attempt_id ? <a
            href={`/projects/${decision.project_slug}/attempts/${entry.attempt_id}`}
            onClick={(event) => {
              if (
                event.button !== 0 ||
                event.metaKey ||
                event.ctrlKey ||
                event.shiftKey ||
                event.altKey
              )
                return;
              event.preventDefault();
              const href = event.currentTarget.getAttribute("href");
              if (!href) return;
              window.history.pushState({}, "", href);
              window.dispatchEvent(new PopStateEvent("popstate"));
            }}
          >
            Attempt {entry.attempt_id}
          </a> : <strong>Intake evidence</strong>}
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
              <strong>{event.answer}</strong> · {event.actor_context
                ? `External customer contact: ${customerContacts.find((contact) => contact.id === event.actor_context?.contact_id)?.label?.trim() || "Unlabeled contact"} · sheet ${event.actor_context.sheet_id}`
                : event.subject} ·{" "}
              {new Date(event.created_at).toLocaleString()}
            </li>
          ))}
        </ol>
      ) : (
        <p className="muted">No answers recorded.</p>
      )}
      {gate && attemptId && attemptStage ? (
        <GateDecisionControls
          orgId={orgId}
          decisionId={decision.id}
          gate={gate}
          attemptId={attemptId}
          attemptStage={attemptStage}
          audience={decision.audience}
          role={role}
          disabled={decision.answer_state !== "open"}
          onAnswered={onGateAnswered}
        />
      ) : null}
      {gate && !attemptStage ? (
        <p className="muted">This gate decision has no source attempt.</p>
      ) : null}
      {gate ? null : decision.answer_state === "open" && decision.audience === "member" ? (
        <form className="decision-answer" onSubmit={onSubmit}>
          <h3>Answer this decision</h3>
          {decision.options.length ? (
            <fieldset>
              <legend>Choose an option</legend>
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
            </fieldset>
          ) : null}
          <label className="field">
            Or enter a free-text answer
            <textarea
              rows={3}
              value={customAnswer ? answer : ""}
              onChange={(event) => {
                setAnswer(event.target.value);
                setCustomAnswer(true);
              }}
            />
            <small>
              {new TextEncoder().encode(customAnswer ? answer : "").length}/4000
              bytes
            </small>
          </label>
          <button
            type="submit"
            disabled={
              busy ||
              !answer.trim() ||
              (customAnswer &&
                new TextEncoder().encode(answer).length > 4000)
            }
          >
            {busy ? "Saving…" : "Submit answer"}
          </button>
        </form>
      ) : !gate && decision.answer_state === "open" ? (
        <p className="muted">Not answerable by members.</p>
      ) : null}
    </article>
  );
}
