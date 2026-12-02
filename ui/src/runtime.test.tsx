import { AssistantRuntimeProvider, useAui } from "@assistant-ui/react";
import { useEffect } from "react";
import { render, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { runtimeOptions, useFactoryRuntime } from "./runtime";

const pendingToolCall =
  'data: {"content":[{"type":"tool-call","toolCallId":"call-1","toolName":"submit_attempt","args":{"project_id":"p1","prompt":"add a page"}}],"status":"complete"}\n\n';
const answer =
  'data: {"content":[{"type":"text","text":"done"}],"status":"complete"}\n\n';

function chatResponse(frame: string): Response {
  return new Response(`${frame}data: [DONE]\n\n`, {
    status: 200,
    headers: { "content-type": "text/event-stream" },
  });
}

function Start({ text }: { text: string }) {
  const aui = useAui();
  useEffect(() => {
    aui.thread.append(text);
  }, [aui, text]);
  return null;
}

function Harness({ text }: { text: string }) {
  const runtime = useFactoryRuntime("thread-1");
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <Start text={text} />
    </AssistantRuntimeProvider>
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("factory runtime", () => {
  it("runs one client step because the server owns the tool loop", () => {
    expect(runtimeOptions.maxSteps).toBe(1);
  });

  it("calls the model once for a completed answer", async () => {
    const fetchMock = vi.fn(async () => chatResponse(answer));
    vi.stubGlobal("fetch", fetchMock);

    render(<Harness text="add a page" />);

    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    await new Promise((resolve) => setTimeout(resolve, 50));

    expect(fetchMock).toHaveBeenCalledTimes(1);
  });

  it("calls the model once when a tool call is left pending", async () => {
    const fetchMock = vi.fn(async () => chatResponse(pendingToolCall));
    vi.stubGlobal("fetch", fetchMock);

    render(<Harness text="add a page" />);

    await waitFor(() => expect(fetchMock).toHaveBeenCalledTimes(1));
    await new Promise((resolve) => setTimeout(resolve, 50));

    expect(fetchMock).toHaveBeenCalledTimes(1);
  });
});
