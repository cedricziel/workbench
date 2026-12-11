import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DecisionInboxPage } from "./DecisionInboxPage";
import { ShellContext } from "./shell";

const gate = {
  name: "preview",
  attempt_id: "attempt-1",
  attempt_stage: "awaiting_preview",
};

function history(answerState: "open" | "answered", stage: string | null) {
  return {
    decision: {
      id: "decision-1",
      project_id: "project-1",
      project_slug: "coffee",
      project_name: "Coffee",
      title: "Can we ship this candidate?",
      question: "Can we ship this candidate?",
      kind: "direction",
      evidence: [],
      options: [
        { value: "proceed", label: "Proceed" },
        { value: "stop", label: "Stop" },
      ],
      default_applied: null,
      blocking: "blocks-release",
      audience: "member",
      gate: { ...gate, attempt_stage: stage },
      answer_state: answerState,
      answer: answerState === "answered" ? "proceed" : null,
      answered_by: answerState === "answered" ? "user" : null,
      answered_at: answerState === "answered" ? "2026-01-02T00:00:00Z" : null,
      dedupe_key: "gate-decision",
      previous_decision_id: null,
      affected_work_items: [],
      source_attempt_ids: ["attempt-1"],
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-02T00:00:00Z",
    },
    events: answerState === "answered"
      ? [{ id: "event-1", subject: "user", answer: "proceed", resulting_work_item_ids: [], created_at: "2026-01-02T00:00:00Z" }]
      : [],
  };
}

afterEach(() => vi.unstubAllGlobals());

describe("decision inbox gates", () => {
  it("shows customer data-gap evidence and external sheet attribution", async () => {
    const customerHistory = {
      decision: {
        ...history("answered", null).decision,
        title: "Please provide the missing field: email",
        question: "Please provide the missing field: email",
        kind: "data-gap",
        audience: "customer",
        evidence: [{
          attempt_id: null,
          evidence: { intake_id: "intake-1", content_digest: "sha256:test", header: ["name"], row_count: 2 },
          created_at: "2026-01-02T00:00:00Z",
        }],
      },
      events: [{
        id: "event-1",
        subject: "customer-sheet:sheet-1:contact-1",
        actor_context: { contact_id: "contact-1", sheet_id: "sheet-1" },
        answer: "customer answer",
        resulting_work_item_ids: [],
        created_at: "2026-01-03T00:00:00Z",
      }],
    };
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/history")) return new Response(JSON.stringify(customerHistory));
      if (url.endsWith("/customer-contacts")) return new Response(JSON.stringify([
        { id: "contact-1", project_id: "project-1", label: "Acme", language_tag: "en" },
      ]));
      return new Response(JSON.stringify({ groups: [], answered_since_last_look: [] }));
    }));
    render(
      <ShellContext.Provider value={{ projectId: "project-1", projects: [], selectProject: vi.fn() }}>
        <DecisionInboxPage
          orgId="org-inbox-customer"
          role="member"
          decisionId="decision-1"
          onSelectDecision={vi.fn()}
          onOpenBoard={vi.fn()}
        />
      </ShellContext.Provider>,
    );

    expect(await screen.findByText("email", { exact: true })).toBeInTheDocument();
    expect(screen.getByText(/\"header\": \[/)).toBeInTheDocument();
    expect(await screen.findByText(/External customer contact: Acme · sheet sheet-1/)).toBeInTheDocument();
    expect(screen.queryByText("customer-sheet:sheet-1:contact-1")).not.toBeInTheDocument();
  });

  it("explains when a gate link has no source attempt state", async () => {
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL) => {
      const url = String(input);
      if (url.endsWith("/history")) {
        return new Response(JSON.stringify(history("open", null)));
      }
      return new Response(JSON.stringify({ groups: [], answered_since_last_look: [] }));
    }));
    render(
      <ShellContext.Provider value={{ projectId: "project-1", projects: [], selectProject: vi.fn() }}>
        <DecisionInboxPage
          orgId="org-inbox-orphan"
          role="member"
          decisionId="decision-1"
          onSelectDecision={vi.fn()}
          onOpenBoard={vi.fn()}
        />
      </ShellContext.Provider>,
    );

    expect(await screen.findByText("This gate decision has no source attempt.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Proceed" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Answer this decision" })).not.toBeInTheDocument();
  });

  it("uses gate controls and reloads answer history after answering", async () => {
    let inboxReads = 0;
    let historyReads = 0;
    const fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.endsWith("/decision-inbox")) {
        inboxReads += 1;
        return new Response(JSON.stringify(inboxReads === 1
          ? {
              groups: [{ blocking: "blocks-release", kind: "direction", decisions: [{
                id: "decision-1",
                project_id: "project-1",
                project_slug: "coffee",
                project_name: "Coffee",
                question: "Can we ship this candidate?",
                kind: "direction",
                blocking: "blocks-release",
                audience: "member",
                gate,
                options: [{ value: "proceed", label: "Proceed" }, { value: "stop", label: "Stop" }],
                default_applied: null,
                answer_state: "open",
                evidence: [],
                source_attempt_ids: ["attempt-1"],
                affected_work_item_ids: [],
                created_at: "2026-01-01T00:00:00Z",
                updated_at: "2026-01-01T00:00:00Z",
                changed: true,
              }] }],
              answered_since_last_look: [],
            }
          : { groups: [], answered_since_last_look: [] }));
      }
      if (url.endsWith("/history")) {
        historyReads += 1;
        return new Response(JSON.stringify(history(historyReads === 1 ? "open" : "answered", historyReads === 1 ? "awaiting_preview" : "queued")));
      }
      if (url.endsWith("/answer")) {
        return new Response(JSON.stringify({
          id: "event-1",
          decision_id: "decision-1",
          answer: "proceed",
          subject: "user",
          created_at: "2026-01-02T00:00:00Z",
          attempt: { id: "attempt-1", stage: "queued" },
        }));
      }
      return new Response("{}", { status: 200 });
    });
    vi.stubGlobal("fetch", fetch);
    function Inbox() {
      const [decisionId, setDecisionId] = useState<string | null>(null);
      return (
        <ShellContext.Provider value={{ projectId: "project-1", projects: [], selectProject: vi.fn() }}>
          <DecisionInboxPage
            orgId="org-inbox-gate"
            role="admin"
            decisionId={decisionId}
            onSelectDecision={setDecisionId}
            onOpenBoard={vi.fn()}
          />
        </ShellContext.Provider>
      );
    }
    render(<Inbox />);

    fireEvent.click(await screen.findByRole("button", { name: /Can we ship this candidate/ }));
    expect(await screen.findByText("Audience: member")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Proceed" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Answer this decision" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Proceed" }));
    await waitFor(() => expect(historyReads).toBe(2));
    await waitFor(() => {
      expect(screen.getAllByRole("listitem").some((item) =>
        item.textContent?.includes("proceed") && item.textContent.includes("user"),
      )).toBe(true);
    });
    expect(screen.getByText("Attempt queued")).toBeInTheDocument();
  });
});
