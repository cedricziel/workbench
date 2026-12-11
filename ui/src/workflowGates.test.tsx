import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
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
    const spec = screen.getByRole("group", { name: "Spec" });
    expect(within(spec).getByLabelText("Enabled")).toBeDisabled();
    expect(within(spec).getByLabelText("Lock project setting")).toBeDisabled();
  });

  it("lets admins update enabled and locked policy values", async () => {
    const updatedPolicy = {
      ...policy,
      spec: { enabled: false, locked: false },
    };
    const fetch = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) =>
      new Response(JSON.stringify(init?.method === "PATCH" ? updatedPolicy : policy)),
    );
    vi.stubGlobal("fetch", fetch);
    render(<OrgWorkflowSettingsPage orgId="org-1" role="admin" />);
    const spec = await screen.findByRole("group", { name: "Spec" });
    const enabled = within(spec).getByLabelText("Enabled");
    fireEvent.click(enabled);

    await waitFor(() =>
      expect(fetch).toHaveBeenCalledWith(
        "/api/orgs/org-1/workflow-policy",
        expect.objectContaining({
          method: "PATCH",
          body: JSON.stringify({ spec: { enabled: false, locked: false } }),
        }),
      ),
    );
    await waitFor(() => expect(screen.getAllByLabelText("Enabled")[0]).not.toBeChecked());
  });

  it("shows inherited values and prevents overriding locked gates", async () => {
    vi.stubGlobal("fetch", vi.fn(async () => new Response(JSON.stringify(projectSettings))));
    render(<ProjectWorkflowSettingsPage projectId="project-1" />);

    expect(await screen.findByText("Inherit · enabled by organization")).toBeInTheDocument();
    const preview = screen.getByLabelText("Preview project setting");
    expect(preview).toBeDisabled();
    expect(screen.getByText("Locked by organization: disabled")).toBeInTheDocument();
  });

  it("clears a project override by sending null", async () => {
    const updated = {
      ...projectSettings,
      "operator-review": {
        ...projectSettings["operator-review"],
        project_override: null,
      },
    };
    const fetch = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) =>
      new Response(JSON.stringify(init?.method === "PATCH" ? updated : projectSettings)),
    );
    vi.stubGlobal("fetch", fetch);
    render(<ProjectWorkflowSettingsPage projectId="project-1" />);

    const setting = await screen.findByLabelText("Operator review project setting");
    fireEvent.change(setting, { target: { value: "inherit" } });

    await waitFor(() =>
      expect(fetch).toHaveBeenCalledWith(
        "/api/projects/project-1/workflow-gates",
        expect.objectContaining({
          method: "PATCH",
          body: JSON.stringify({ "operator-review": null }),
        }),
      ),
    );
  });

  it("reloads project gate settings after a conflict", async () => {
    const refreshed = {
      ...projectSettings,
      spec: { ...projectSettings.spec, project_override: false, enabled: false },
    };
    let reads = 0;
    const fetch = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
      if (init?.method === "PATCH") {
        return new Response(JSON.stringify({ error: "gate is locked" }), { status: 409 });
      }
      reads += 1;
      return new Response(JSON.stringify(reads === 1 ? projectSettings : refreshed));
    });
    vi.stubGlobal("fetch", fetch);
    render(<ProjectWorkflowSettingsPage projectId="project-1" />);
    const setting = await screen.findByLabelText("Spec project setting");
    fireEvent.change(setting, { target: { value: "true" } });

    expect(await screen.findByRole("alert")).toHaveTextContent("gate is locked");
    await waitFor(() => expect(setting).toHaveValue("false"));
    expect(fetch).toHaveBeenCalledTimes(3);
  });

  it("skips empty organization ids and ignores a cancelled load after the id changes", async () => {
    let releaseFirst!: (response: Response) => void;
    const first = new Promise<Response>((resolve) => { releaseFirst = resolve; });
    const second = { ...policy, spec: { enabled: false, locked: false } };
    const fetch = vi.fn(async (input: RequestInfo | URL) =>
      String(input).includes("org-1") ? first : new Response(JSON.stringify(second)),
    );
    vi.stubGlobal("fetch", fetch);
    const view = render(<OrgWorkflowSettingsPage orgId="" role="owner" />);
    expect(fetch).not.toHaveBeenCalled();
    view.rerender(<OrgWorkflowSettingsPage orgId="org-1" role="owner" />);
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    view.rerender(<OrgWorkflowSettingsPage orgId="org-2" role="owner" />);
    await waitFor(() => expect(within(screen.getByRole("group", { name: "Spec" })).getByLabelText("Enabled")).not.toBeChecked());
    releaseFirst(new Response(JSON.stringify(policy)));
    await waitFor(() => expect(within(screen.getByRole("group", { name: "Spec" })).getByLabelText("Enabled")).not.toBeChecked());
  });

  it("skips empty project ids and ignores a cancelled load after the id changes", async () => {
    let releaseFirst!: (response: Response) => void;
    const first = new Promise<Response>((resolve) => { releaseFirst = resolve; });
    const second = {
      ...projectSettings,
      project_id: "project-2",
      spec: { ...projectSettings.spec, project_override: false, enabled: false },
    };
    const fetch = vi.fn(async (input: RequestInfo | URL) =>
      String(input).includes("project-1") ? first : new Response(JSON.stringify(second)),
    );
    vi.stubGlobal("fetch", fetch);
    const view = render(<ProjectWorkflowSettingsPage projectId="" />);
    expect(fetch).not.toHaveBeenCalled();
    view.rerender(<ProjectWorkflowSettingsPage projectId="project-1" />);
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(1));
    view.rerender(<ProjectWorkflowSettingsPage projectId="project-2" />);
    const setting = await screen.findByLabelText("Spec project setting");
    expect(setting).toHaveValue("false");
    releaseFirst(new Response(JSON.stringify(projectSettings)));
    await waitFor(() => expect(setting).toHaveValue("false"));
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

  it.each(["owner", "admin"])("shows operator controls to %s members", (role) => {
    const { rerender } = render(
      <GateDecisionControls
        orgId="org-1"
        decisionId="decision-1"
        gate="operator-review"
        attemptId="attempt-1"
        attemptStage="awaiting_operator_review"
        audience="operator"
      />,
    );
    expect(screen.getByText("An org owner or admin must answer this gate.")).toBeInTheDocument();

    rerender(
      <GateDecisionControls
        orgId="org-1"
        decisionId="decision-1"
        gate="operator-review"
        attemptId="attempt-1"
        attemptStage="awaiting_operator_review"
        audience="operator"
        role={role}
      />,
    );
    expect(screen.getByRole("button", { name: "Proceed" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Stop" })).toBeInTheDocument();
  });

  it("confirms stop, shows its saving state, and submits only after confirmation", async () => {
    let finish!: (response: Response) => void;
    const response = new Promise<Response>((resolve) => { finish = resolve; });
    const fetch = vi.fn(async () => response);
    const confirm = vi.fn().mockReturnValueOnce(false).mockReturnValueOnce(true);
    vi.stubGlobal("fetch", fetch);
    vi.stubGlobal("confirm", confirm);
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
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(confirm).toHaveBeenCalled();
    expect(fetch).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    expect(await screen.findByRole("button", { name: "Saving…" })).toBeDisabled();
    finish(new Response(JSON.stringify({
      id: "event-1",
      decision_id: "decision-1",
      answer: "stop",
      subject: "user",
      created_at: "2026-01-02T00:00:00Z",
      attempt: { id: "attempt-1", stage: "failed" },
    })));
    expect(await screen.findByText("Attempt failed")).toBeInTheDocument();
  });

  it.each([["proceed", "queued"], ["stop", "failed"]])(
    "posts %s to the existing answer route and shows the returned attempt stage",
    async (verdict, stage) => {
      vi.stubGlobal("confirm", vi.fn(() => true));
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
