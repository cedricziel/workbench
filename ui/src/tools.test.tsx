import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  AttemptTool,
  AttemptsTool,
  DiscoveryTool,
  ProjectTool,
  ProjectsTool,
  ToolBoundary,
  ToolFallback,
} from "./ChatPage";
import { LiveStateContext, type LiveContextValue } from "./live";

const attempt = {
  id: "attempt-1",
  project_id: "project-1",
  discovery_revision: 1,
  prompt: "add opening hours",
  stage: "deployed",
  logs: [{ at: "2026-01-01T00:00:00Z", message: "attempt queued" }],
  error: null,
  deployment: {
    url: "/apps/projects/coffee-shop/",
    adapter: "local",
    target: "/data/deployments/project-1/attempt-1",
  },
};

const project = {
  id: "project-1",
  slug: "coffee-shop",
  name: "Coffee Shop",
  url: "/apps/projects/coffee-shop/",
  repository_url: "file:///data/repos/coffee-shop.git",
};

function liveValue(
  overrides: Partial<LiveContextValue> = {},
): LiveContextValue {
  return {
    projects: [],
    attempts: {},
    deleted: new Set(),
    loaded: true,
    error: null,
    connected: true,
    refreshProjects: async () => {},
    rememberProject: () => {},
    clearError: () => {},
    subscribe: () => () => {},
    ...overrides,
  };
}

describe("tool cards", () => {
  it("asks for a decision on the batch and lists its targets", () => {
    const respondToApproval = vi.fn();
    render(
      <DiscoveryTool
        toolName="write_discovery"
        args={{ operations: [{ type: "create_story", arguments: { title: "Open a tab" } }] }}
        approval={{ id: "approval-pending" }}
        respondToApproval={respondToApproval}
      />,
    );

    expect(screen.getByText("Open a tab")).toBeInTheDocument();
    screen.getByRole("button", { name: "Allow" }).click();
    expect(respondToApproval).toHaveBeenCalledWith({ approved: true });
  });

  it("keeps generic approval controls when batch operations are malformed", () => {
    const respondToApproval = vi.fn();
    render(
      <DiscoveryTool
        toolName="write_discovery"
        args={{ operations: [{ arguments: { title: "Open a tab" } }] }}
        approval={{ id: "approval-pending" }}
        respondToApproval={respondToApproval}
      />,
    );

    expect(screen.getByRole("button", { name: "Allow" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Deny" })).toBeInTheDocument();
  });

  it("marks the failed operation in a batch error", () => {
    render(
      <DiscoveryTool
        toolName="write_discovery"
        args={{
          operations: [
            { type: "create_persona", arguments: { name: "Dana" } },
            { type: "create_story", arguments: { title: "Open a tab" } },
          ],
        }}
        isError
        result={{ index: 1, status: 409, error: "persona is not on roster" }}
      />,
    );

    const failedOperation = screen.getByText("create story").closest("li");
    expect(failedOperation).toHaveTextContent("failed");
    expect(failedOperation).toHaveTextContent("Open a tab");
  });

  it("renders a failed attempt as an error card", () => {
    render(
      <AttemptTool
        toolName="submit_attempt"
        isError
        result={{ error: "attempt not found" }}
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("attempt not found");
    expect(screen.queryByText("Open deployment")).not.toBeInTheDocument();
  });

  it("renders a deployed attempt", () => {
    render(<AttemptTool toolName="get_attempt" result={attempt} />);
    expect(screen.getByText("deployed")).toBeInTheDocument();
    expect(screen.getByText("Open deployment")).toHaveAttribute(
      "href",
      "/apps/projects/coffee-shop/",
    );
    expect(screen.getByText("add opening hours")).toBeInTheDocument();
  });

  it("does not misreport a failed project list", () => {
    render(
      <ProjectsTool
        toolName="list_projects"
        isError
        result={{ error: "project not found" }}
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("project not found");
    expect(screen.queryByText("No projects yet.")).not.toBeInTheDocument();
  });

  it("falls back for an unexpected success shape", () => {
    render(<ProjectTool toolName="get_project" result={{ nope: true }} />);
    expect(screen.getByText("get_project")).toBeInTheDocument();
    expect(screen.getByText(/"nope"/)).toBeInTheDocument();
  });

  it("renders a failed tool list entry", () => {
    render(
      <AttemptsTool
        toolName="list_attempts"
        isError
        result={{ error: "unknown project" }}
      />,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("unknown project");
  });

  it("renders a generic fallback", () => {
    render(<ToolFallback toolName="wait_for_attempt" result={{ ok: true }} />);
    expect(screen.getByText("wait_for_attempt")).toBeInTheDocument();
    expect(screen.getByText(/"ok"/)).toBeInTheDocument();
  });

  it("contains a renderer crash", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    function Explode(): never {
      throw new Error("boom");
    }
    render(
      <ToolBoundary toolName="explode">
        <Explode />
      </ToolBoundary>,
    );
    expect(screen.getByRole("alert")).toHaveTextContent(
      "This tool card failed to render",
    );
    vi.restoreAllMocks();
  });

  it("renders a live attempt over the tool snapshot", () => {
    render(
      <LiveStateContext.Provider
        value={liveValue({
          attempts: {
            "attempt-1": {
              ...attempt,
              stage: "building",
              deployment: null,
            },
          },
        })}
      >
        <AttemptTool toolName="submit_attempt" result={attempt} />
      </LiveStateContext.Provider>,
    );

    expect(screen.getByText("Attempt building")).toBeInTheDocument();
    expect(screen.queryByText("Open deployment")).not.toBeInTheDocument();
  });

  it("shows a deleted project instead of stale links", () => {
    render(
      <LiveStateContext.Provider
        value={liveValue({ deleted: new Set(["project-1"]) })}
      >
        <ProjectTool toolName="get_project" result={project} />
      </LiveStateContext.Provider>,
    );

    expect(screen.getByText("This project was deleted.")).toBeInTheDocument();
    expect(
      screen.queryByRole("link", { name: project.url }),
    ).not.toBeInTheDocument();
  });
});
