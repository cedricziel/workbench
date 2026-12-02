import { describe, expect, it } from "vitest";
import { readChatStream, type ServerFrame } from "./sse";

function responseFrom(chunks: string[]): Response {
  const encoder = new TextEncoder();
  return new Response(
    new ReadableStream({
      start(controller) {
        for (const chunk of chunks) controller.enqueue(encoder.encode(chunk));
        controller.close();
      },
    }),
    { headers: { "content-type": "text/event-stream" } },
  );
}

async function collect(response: Response): Promise<ServerFrame[]> {
  const frames: ServerFrame[] = [];
  for await (const frame of readChatStream(response)) frames.push(frame);
  return frames;
}

describe("readChatStream", () => {
  it("reads text, tool calls, completion, and DONE", async () => {
    const response = responseFrom([
      'data: {"content":[{"type":"reasoning","text":"Think"},{"type":"text","text":"Hel"}],"status":"running"}\n\n',
      'data: {"content":[{"type":"reasoning","text":"Think"},{"type":"text","text":"Hello"},{"type":"tool-call","toolCallId":"c1","toolName":"list_projects","args":{}}],"status":"running"}\n\n',
      'data: {"content":[{"type":"reasoning","text":"Think"},{"type":"text","text":"Hello"},{"type":"tool-call","toolCallId":"c1","toolName":"list_projects","args":{},"result":{"items":[]}}],"status":"complete"}\n\n',
      "data: [DONE]\n\n",
    ]);

    const frames = await collect(response);
    expect(frames).toHaveLength(3);
    expect(frames[0].content[0]).toEqual({
      type: "reasoning",
      text: "Think",
    });
    expect(frames[0].content[1]).toEqual({ type: "text", text: "Hel" });
    expect(frames[1].content[2]).toMatchObject({
      type: "tool-call",
      toolCallId: "c1",
      toolName: "list_projects",
    });
    expect(frames[2].status).toBe("complete");
  });

  it("survives frames split across chunks", async () => {
    const response = responseFrom([
      'data: {"content":[{"type":"text","text":"a"',
      '}],"status":"running"}\n',
      "\n",
      "data: [DONE]\n\n",
    ]);
    const frames = await collect(response);
    expect(frames).toHaveLength(1);
    expect(frames[0].content).toEqual([{ type: "text", text: "a" }]);
  });

  it("throws on an error frame", async () => {
    const response = responseFrom(['data: {"error":"model down"}\n\n']);
    await expect(collect(response)).rejects.toThrow("model down");
  });
});
