import { render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "./App";
import railCss from "./styles.css?raw";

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
    expect(
      screen.getByRole("button", { name: "Attempts" }),
    ).not.toHaveAttribute("aria-current");
  });
});

describe("navigation rail on a phone", () => {
  const labels = [
    "Overview",
    "Board",
    "Discovery",
    "Chat",
    "Decision Inbox",
    "Organization workflow",
    "Attempts",
  ];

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
    vi.stubGlobal("innerWidth", 375);
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    window.history.pushState({}, "", "/");
  });

  it("renders readable labels, never single letters", () => {
    render(<App />);
    const rail = screen.getByRole("navigation", { name: "Destinations" });
    const buttons = within(rail).getAllByRole("button");
    expect(buttons.map((button) => button.textContent)).toEqual(labels);
    for (const button of buttons) {
      expect(button.textContent?.trim().length).toBeGreaterThan(1);
    }
  });

  it("does not shrink the rail labels to their first letter at <=720px", () => {
    const phoneRules = [
      ...railCss.matchAll(/@media\s*\(max-width:\s*720px\)\s*\{/g),
    ]
      .map((match) => {
        let depth = 1;
        let end = match.index! + match[0].length;
        while (depth > 0 && end < railCss.length) {
          const char = railCss[end++];
          if (char === "{") depth++;
          if (char === "}") depth--;
        }
        return railCss.slice(match.index!, end);
      })
      .join("\n");
    expect(phoneRules).toMatch(/\.rail\b/);
    expect(railCss).not.toMatch(/\.rail[^{]*::first-letter/);
    const railRules = [...phoneRules.matchAll(/\.rail[^{}]*\{([^}]*)\}/g)]
      .map((match) => match[1])
      .join("\n");
    expect(railRules).not.toMatch(/font-size:\s*0(?![.\d])/);
    expect(railRules).not.toMatch(/display:\s*none|visibility:\s*hidden/);
  });
});
