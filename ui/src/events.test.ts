import { describe, expect, it } from "vitest";
import {
  applyLiveEvent,
  initialLiveState,
  parseLiveEvent,
  type LiveState,
} from "./events";
import type { Attempt } from "./attempts";
import type { Project } from "./projects";

const project = (id: string, name: string): Project => ({
  id,
  slug: name.toLowerCase().replace(/\s+/g, "-"),
  name,
  url: `/apps/projects/${id}/`,
  repository_url: `file:///repos/${id}.git`,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  deleted_at: null,
});

const attempt = (id: string, stage: string): Attempt => ({
  id,
  project_id: "p1",
  discovery_revision: 1,
  prompt: "add opening hours",
  stage,
  logs: [{ at: "2026-01-01T00:00:00Z", message: "attempt queued" }],
  error: null,
  deployment: null,
});

describe("live event reducer", () => {
  it("applies project lifecycle events", () => {
    let state: LiveState = initialLiveState;
    state = applyLiveEvent(state, {
      type: "project.created",
      project: project("p1", "Coffee"),
    });
    expect(state.projects.map((item) => item.id)).toEqual(["p1"]);

    state = applyLiveEvent(state, {
      type: "project.created",
      project: project("p2", "Notes"),
    });
    expect(state.projects.map((item) => item.id)).toEqual(["p2", "p1"]);

    state = applyLiveEvent(state, {
      type: "project.updated",
      project: project("p1", "Roastery"),
    });
    expect(state.projects.find((item) => item.id === "p1")?.name).toBe(
      "Roastery",
    );
    expect(state.projects.map((item) => item.id)).toEqual(["p2", "p1"]);

    state = applyLiveEvent(state, {
      type: "project.deleted",
      project: { ...project("p1", "Roastery"), deleted_at: "2026-01-02" },
    });
    expect(state.projects.map((item) => item.id)).toEqual(["p2"]);
    expect(state.deleted.has("p1")).toBe(true);
  });

  it("parses a board update", () => {
    expect(parseLiveEvent("board.updated", JSON.stringify({ project_id: "p1" }))).toEqual({
      type: "board.updated",
      project_id: "p1",
    });
    expect(parseLiveEvent("board.updated", "{}")).toBeNull();
  });

  it("applies attempt updates and deployment activation", () => {
    let state: LiveState = initialLiveState;
    state = applyLiveEvent(state, {
      type: "attempt.queued",
      attempt: attempt("a1", "queued"),
    });
    expect(state.attempts.a1.stage).toBe("queued");

    state = applyLiveEvent(state, {
      type: "attempt.updated",
      attempt: {
        ...attempt("a1", "deployed"),
        deployment: {
          url: "/apps/projects/coffee/",
          adapter: "local",
          target: "/data/deployments",
        },
      },
    });
    expect(state.attempts.a1.stage).toBe("deployed");
    expect(state.attempts.a1.deployment?.url).toBe("/apps/projects/coffee/");

    state = applyLiveEvent(state, {
      type: "deployment.activated",
      project_id: "p1",
      attempt_id: "a1",
      url: "/apps/projects/roastery/",
    });
    expect(state.attempts.a1.deployment?.url).toBe("/apps/projects/roastery/");

    const before = state;
    state = applyLiveEvent(state, {
      type: "deployment.activated",
      project_id: "p1",
      attempt_id: "missing",
      url: "/apps/projects/missing/",
    });
    expect(state).toBe(before);
  });

  it("marks projects missing from a snapshot as deleted and ignores resync", () => {
    const existing: LiveState = {
      ...initialLiveState,
      projects: [project("p1", "Coffee")],
    };

    const snapshotted = applyLiveEvent(existing, {
      type: "snapshot",
      projects: [project("p2", "Notes")],
    });
    expect(snapshotted.projects.map((item) => item.id)).toEqual(["p2"]);
    expect(snapshotted.deleted.has("p1")).toBe(true);

    expect(applyLiveEvent(snapshotted, { type: "resync", seq: 4 })).toBe(
      snapshotted,
    );
  });
});

describe("live event parser", () => {
  it("parses known events", () => {
    expect(
      parseLiveEvent(
        "project.created",
        JSON.stringify(project("p1", "Coffee")),
      ),
    ).toEqual({ type: "project.created", project: project("p1", "Coffee") });
    expect(
      parseLiveEvent(
        "attempt.updated",
        JSON.stringify(attempt("a1", "building")),
      ),
    ).toEqual({ type: "attempt.updated", attempt: attempt("a1", "building") });
    expect(
      parseLiveEvent(
        "deployment.activated",
        JSON.stringify({ project_id: "p1", attempt_id: "a1", url: "/x/" }),
      ),
    ).toEqual({
      type: "deployment.activated",
      project_id: "p1",
      attempt_id: "a1",
      url: "/x/",
    });
    expect(parseLiveEvent("resync", JSON.stringify({ seq: 3 }))).toEqual({
      type: "resync",
      seq: 3,
    });
  });

  it("ignores unknown names and malformed payloads", () => {
    expect(parseLiveEvent("work_item.moved", "{}")).toBeNull();
    expect(parseLiveEvent("project.created", "{nope")).toBeNull();
    expect(
      parseLiveEvent("project.created", JSON.stringify({ id: "x" })),
    ).toBeNull();
    expect(parseLiveEvent("attempt.updated", "null")).toBeNull();
  });
});
