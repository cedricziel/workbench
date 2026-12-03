import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { OfflineBanner, registerServiceWorker } from "./pwa";

function setOnline(value: boolean) {
  Object.defineProperty(navigator, "onLine", { value, configurable: true });
  window.dispatchEvent(new Event(value ? "online" : "offline"));
}

describe("OfflineBanner", () => {
  afterEach(() => setOnline(true));

  it("shows while offline and hides when the connection returns", () => {
    render(<OfflineBanner />);
    expect(screen.queryByRole("status")).not.toBeInTheDocument();

    act(() => setOnline(false));
    expect(screen.getByRole("status")).toHaveTextContent(/offline/i);

    act(() => setOnline(true));
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });
});

describe("registerServiceWorker", () => {
  it("registers the root worker without the HTTP cache in production", () => {
    const register = vi.fn().mockResolvedValue({});
    registerServiceWorker(true, { register });
    expect(register).toHaveBeenCalledWith("/sw.js", {
      scope: "/",
      updateViaCache: "none",
    });
  });

  it("does nothing in development", () => {
    const register = vi.fn();
    registerServiceWorker(false, { register });
    expect(register).not.toHaveBeenCalled();
  });
});
