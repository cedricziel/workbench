import { useMemo } from "react";
import {
  useLocalRuntime,
  type ChatModelAdapter,
  type ThreadMessage,
} from "@assistant-ui/react";
import { readChatStream } from "./sse";

type ServerMessage = {
  role: "user" | "assistant";
  content: unknown[];
};

type ServerPart =
  | { type: "text"; text: string }
  | {
      type: "tool-call";
      toolCallId: string;
      toolName: string;
      args: unknown;
      result: unknown;
      isError: boolean | undefined;
    };

function toServerMessages(messages: readonly ThreadMessage[]): ServerMessage[] {
  return messages.flatMap((message) => {
    if (message.role !== "user" && message.role !== "assistant") return [];
    const content: ServerPart[] = [];
    for (const part of message.content) {
      if (part.type === "text") {
        content.push({ type: "text", text: part.text });
      } else if (part.type === "tool-call") {
        content.push({
          type: "tool-call",
          toolCallId: part.toolCallId,
          toolName: part.toolName,
          args: part.args,
          result: part.result,
          isError: part.isError,
        });
      }
    }
    return content.length > 0 ? [{ role: message.role, content }] : [];
  });
}

export function useFactoryRuntime(projectId: string | null) {
  const adapter = useMemo<ChatModelAdapter>(
    () => ({
      async *run({ messages, abortSignal }) {
        const response = await fetch("/api/chat", {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            messages: toServerMessages(messages),
            ...(projectId ? { project_id: projectId } : {}),
          }),
          signal: abortSignal,
        });

        if (!response.ok) {
          const body = (await response.json().catch(() => ({}))) as {
            error?: string;
          };
          throw new Error(
            body.error ?? `the chat request failed (${response.status})`,
          );
        }

        for await (const frame of readChatStream(response)) {
          yield {
            content: frame.content.map((part) =>
              part.type === "tool-call"
                ? {
                    ...part,
                    argsText: JSON.stringify(part.args ?? {}),
                  }
                : part,
            ) as never,
          };
        }
      },
    }),
    [projectId],
  );

  return useLocalRuntime(adapter);
}
