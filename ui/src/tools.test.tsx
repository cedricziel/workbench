import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import {
  AttemptTool,
  AttemptsTool,
  ProjectTool,
  ProjectsTool,
  ToolBoundary,
  ToolFallback,
} from "./ChatPage";

const attempt = {
  id: "attempt-1",
  project_id: "project-1",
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

describe("tool cards", () => {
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
});
