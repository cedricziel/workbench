import { render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";

describe("navigation rail", () => {
  beforeEach(() => {
    vi.stubGlobal(
      "fetch",
      vi.fn(
        async () =>
          new Response(JSON.stringify({ authenticated: false }), {
            headers: { "content-type": "application/json" },
          }),
      ),
    );
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    window.history.pushState({}, "", "/");
  });

  it("marks only the active destination with aria-current=page", () => {
    window.history.pushState({}, "", "/");
    render(<App />);
    const rail = screen.getByRole("navigation", { name: "Destinations" });
    const current = rail.querySelectorAll('[aria-current="page"]');
    expect(current).toHaveLength(1);
    expect(current[0]).toHaveTextContent("Overview");
    expect(screen.getByRole("button", { name: "Attempts" })).not.toHaveAttribute(
      "aria-current",
    );
  });
});
