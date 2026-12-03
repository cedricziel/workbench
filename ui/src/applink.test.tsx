import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AppLink, resetAppStatus } from "./applink";
import type { LiveEvent } from "./events";
import { LiveStateContext, type LiveContextValue } from "./live";

const url = "/apps/projects/coffee-shop/";

function liveValue(subscribe: LiveContextValue["subscribe"]): LiveContextValue {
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
    subscribe,
  };
}

describe("AppLink", () => {
  const fetchMock = vi.fn();

  beforeEach(() => {
    resetAppStatus();
    fetchMock.mockReset();
    vi.stubGlobal("fetch", fetchMock);
  });
  afterEach(() => vi.unstubAllGlobals());

  it("replaces the link while the app answers 404 and probes once per url", async () => {
    fetchMock.mockResolvedValue(new Response(null, { status: 404 }));
    render(
      <LiveStateContext.Provider value={liveValue(() => () => {})}>
        <AppLink url={url} />
        <AppLink url={url} />
      </LiveStateContext.Provider>,
    );
    expect(await screen.findAllByText("no deployment yet")).toHaveLength(2);
    expect(screen.queryByText("open app")).not.toBeInTheDocument();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(fetchMock).toHaveBeenCalledWith(url, { method: "HEAD" });
  });

  it("keeps the link when the probe is inconclusive", async () => {
    fetchMock.mockRejectedValue(new Error("offline"));
    render(
      <LiveStateContext.Provider value={liveValue(() => () => {})}>
        <AppLink url={url} />
      </LiveStateContext.Provider>,
    );
    await waitFor(() => expect(fetchMock).toHaveBeenCalled());
    expect(screen.getByText("open app")).toHaveAttribute("href", url);
  });

  it("probes again when the project's deployment activates", async () => {
    let emit: (event: LiveEvent) => void = () => {};
    const subscribe: LiveContextValue["subscribe"] = (listener) => {
      emit = listener;
      return () => {};
    };
    fetchMock
      .mockResolvedValueOnce(new Response(null, { status: 404 }))
      .mockResolvedValueOnce(new Response(null, { status: 200 }));
    render(
      <LiveStateContext.Provider value={liveValue(subscribe)}>
        <AppLink url={url} />
      </LiveStateContext.Provider>,
    );
    expect(await screen.findByText("no deployment yet")).toBeInTheDocument();

    act(() =>
      emit({
        type: "deployment.activated",
        project_id: "p1",
        attempt_id: "a1",
        url,
      }),
    );
    expect(await screen.findByText("open app")).toHaveAttribute("href", url);
    expect(fetchMock).toHaveBeenCalledTimes(2);
  });
});
