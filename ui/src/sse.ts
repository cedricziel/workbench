export type ServerPart =
  | { type: "text"; text: string }
  | { type: "reasoning"; text: string }
  | {
      type: "tool-call";
      toolCallId: string;
      toolName: string;
      args?: unknown;
      result?: unknown;
      isError?: boolean;
      approval?: { id: string; approved?: boolean };
    };

export type ServerFrame = {
  content: ServerPart[];
  status: "running" | "complete" | "requires_action";
};

/**
 * Parses the cumulative SSE frames emitted by `POST /api/chat`.
 * A frame replaces the whole assistant message, so callers yield it as-is.
 */
export async function* readChatStream(
  response: Response,
): AsyncGenerator<ServerFrame> {
  if (!response.body) {
    throw new Error("the chat response has no body");
  }

  const reader = response.body.getReader();
  const decoder = new TextDecoder();
  let buffer = "";

  try {
    while (true) {
      const { value, done } = await reader.read();
      if (done) break;
      buffer += decoder.decode(value, { stream: true });

      let boundary = buffer.indexOf("\n\n");
      while (boundary >= 0) {
        const block = buffer.slice(0, boundary);
        buffer = buffer.slice(boundary + 2);

        for (const rawLine of block.split("\n")) {
          const line = rawLine.replace(/\r$/, "");
          if (!line.startsWith("data:")) continue;
          const data = line.slice(5).trim();
          if (!data) continue;
          if (data === "[DONE]") return;

          const frame = JSON.parse(data) as ServerFrame & { error?: string };
          if (frame.error) {
            throw new Error(frame.error);
          }
          yield frame;
        }

        boundary = buffer.indexOf("\n\n");
      }
    }
  } finally {
    reader.releaseLock();
  }
}
