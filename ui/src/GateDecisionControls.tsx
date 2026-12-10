import { useState } from "react";
import { answerDecision, type AnswerEvent } from "./decisions";
import type { WorkflowGate } from "./workflowGates";

export function GateDecisionControls({
  orgId,
  decisionId,
  gate,
  attemptId,
  attemptStage,
  audience,
  role,
  disabled = false,
  onAnswered,
}: {
  orgId: string;
  decisionId: string;
  gate: WorkflowGate;
  attemptId: string;
  attemptStage: string;
  audience: string;
  role?: string;
  disabled?: boolean;
  onAnswered?: (result: AnswerEvent) => void;
}) {
  const [stage, setStage] = useState(attemptStage);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const canAnswer = audience === "member" || role === "owner" || role === "admin";

  const answer = async (verdict: "proceed" | "stop") => {
    setBusy(true);
    setError(null);
    try {
      const result = await answerDecision(orgId, decisionId, verdict);
      if (result.attempt) setStage(result.attempt.stage);
      onAnswered?.(result);
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not answer the gate.");
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="gate-decision" aria-label={`${gate} gate decision`}>
      <p><strong>{gate}</strong> · Attempt {attemptId}</p>
      <p>Attempt {stage}</p>
      <p>Audience: {audience}</p>
      {canAnswer && !disabled ? (
        <div className="settings-actions">
          <button type="button" disabled={busy} onClick={() => void answer("proceed")}>
            {busy ? "Saving…" : "Proceed"}
          </button>
          <button type="button" className="danger" disabled={busy} onClick={() => void answer("stop")}>
            Stop
          </button>
        </div>
      ) : audience === "operator" && role === "member" ? (
        <p className="muted">An org owner or admin must answer this gate.</p>
      ) : null}
      {error ? <p className="banner small" role="alert">{error}</p> : null}
    </section>
  );
}
