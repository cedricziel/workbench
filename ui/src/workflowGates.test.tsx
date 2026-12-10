import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GateDecisionControls } from "./GateDecisionControls";
import {
  OrgWorkflowSettingsPage,
  ProjectWorkflowSettingsPage,
} from "./WorkflowGatesPage";

const policy = {
  org_id: "org-1",
  spec: { enabled: true, locked: false },
  preview: { enabled: false, locked: true },
  "operator-review": { enabled: false, locked: false },
  promote: { enabled: false, locked: false },
};
const projectSettings = {
  project_id: "project-1",
  spec: {
    org_enabled: true,
    locked: false,
    project_override: null,
    enabled: true,
  },
  preview: {
    org_enabled: false,
    locked: true,
    project_override: true,
    enabled: false,
  },
  "operator-review": {
    org_enabled: false,
    locked: false,
    project_override: false,
    enabled: false,
  },
  promote: {
    org_enabled: false,
    locked: false,
    project_override: null,
    enabled: false,
  },
};

afterEach(() => vi.unstubAllGlobals());

describe("workflow settings", () => {
  it("keeps org policy read-only for members", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify(policy))));
    render(<OrgWorkflowSettingsPage orgId="org-1" role="member" />);

    expect(await screen.findByText("Organization workflow gates")).toBeInTheDocument();
    expect(screen.getByLabelText("Spec enabled")).toBeDisabled();
    expect(screen.getByLabelText("Spec locked")).toBeDisabled();
  });

  it("lets admins update enabled and locked policy values", async () => {
    const fetch = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) =>
      new Response(JSON.stringify(init?.method === "PATCH" ? policy : policy)),
    );
    vi.stubGlobal("fetch", fetch);
    render(<OrgWorkflowSettingsPage orgId="org-1" role="admin" />);
    const enabled = await screen.findByLabelText("Spec enabled");
    fireEvent.click(enabled);

    await waitFor(() =>
      expect(fetch).toHaveBeenCalledWith(
        "/api/orgs/org-1/workflow-policy",
        expect.objectContaining({ method: "PATCH" }),
      ),
    );
  });

  it("shows inherited values and prevents overriding locked gates", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify(projectSettings))));
    render(<ProjectWorkflowSettingsPage projectId="project-1" />);

    expect(await screen.findByText("Inherit · enabled by organization")).toBeInTheDocument();
    const preview = screen.getByLabelText("Preview project setting");
    expect(preview).toBeDisabled();
    expect(screen.getByText("Locked by organization: disabled")).toBeInTheDocument();
  });
});

describe("gate decision controls", () => {
  it("hides operator-review verdicts from members", () => {
    render(
      <GateDecisionControls
        orgId="org-1"
        decisionId="decision-1"
        gate="operator-review"
        attemptId="attempt-1"
        attemptStage="awaiting_operator_review"
        audience="operator"
        role="member"
      />,
    );

    expect(screen.getByText("Audience: operator")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Proceed" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Stop" })).not.toBeInTheDocument();
  });

  it.each([["proceed", "queued"], ["stop", "failed"]])(
    "posts %s to the existing answer route and shows the returned attempt stage",
    async (verdict, stage) => {
      const fetch = vi.fn(async (_input: RequestInfo | URL) =>
        new Response(
          JSON.stringify({
            decision_id: "decision-1",
            answer: verdict,
            subject: "cedric",
            created_at: "2026-01-02T00:00:00Z",
            attempt: { id: "attempt-1", stage },
          }),
        ),
      );
      vi.stubGlobal("fetch", fetch);
      render(
        <GateDecisionControls
          orgId="org-1"
          decisionId="decision-1"
          gate="spec"
          attemptId="attempt-1"
          attemptStage="awaiting_spec"
          audience="member"
          role="member"
        />,
      );

      fireEvent.click(screen.getByRole("button", { name: verdict === "proceed" ? "Proceed" : "Stop" }));
      expect(await screen.findByText(`Attempt ${stage}`)).toBeInTheDocument();
      expect(fetch).toHaveBeenCalledWith(
        "/api/orgs/org-1/decisions/decision-1/answer",
        expect.objectContaining({
          method: "POST",
          body: JSON.stringify({ answer: verdict }),
        }),
      );
    },
  );
});
