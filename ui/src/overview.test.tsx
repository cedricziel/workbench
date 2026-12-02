import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Overview } from "./board";
import { LiveStateContext, type LiveContextValue } from "./live";
import { OverviewPage } from "./OverviewPage";
import { ShellContext } from "./shell";
import type { Project } from "./projects";

vi.mock("./board", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./board")>();
  return { ...actual, getOverview: vi.fn() };
});

import { getOverview } from "./board";

const project: Project = {
  id: "project-1",
  slug: "coffee-shop",
  name: "Coffee Shop",
  url: "/apps/projects/coffee-shop/",
  repository_url: "file:///repos/coffee-shop.git",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  deleted_at: null,
};

const overview: Overview = {
  projects: [
    {
      id: project.id,
      slug: project.slug,
      name: project.name,
      url: project.url,
      stages: [
        { stage_id: "backlog", name: "Backlog", count: 2 },
        { stage_id: "progress", name: "In progress", count: 1 },
      ],
      running: 1,
      needs_attention: 2,
    },
  ],
};

function liveValue(): LiveContextValue {
  return {
    projects: [project],
    attempts: {},
    deleted: new Set(),
    loaded: true,
    error: null,
    connected: true,
    refreshProjects: async () => {},
    rememberProject: () => {},
    clearError: () => {},
    subscribe: () => () => {},
  };
}

describe("OverviewPage", () => {
  beforeEach(() => {
    vi.mocked(getOverview).mockResolvedValue(overview);
  });

  it("summarizes live work and exposes the app link", async () => {
    render(
      <ShellContext.Provider
        value={{ projectId: project.id, projects: [project], selectProject: vi.fn() }}
      >
        <LiveStateContext.Provider value={liveValue()}>
          <OverviewPage onOpenBoard={() => {}} />
        </LiveStateContext.Provider>
      </ShellContext.Provider>,
    );
    expect(await screen.findByText("Coffee Shop")).toBeInTheDocument();
    expect(screen.getByText("1 running")).toBeInTheDocument();
    expect(screen.getByText("2 need attention")).toBeInTheDocument();
    expect(screen.getByText("open app")).toHaveAttribute(
      "href",
      "/apps/projects/coffee-shop/",
    );
  });
});
