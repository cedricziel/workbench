import { useMemo } from "react";
import {
  useLocalRuntime,
  type ChatModelAdapter,
  type ChatModelRunResult,
  type ThreadAssistantMessagePart,
  type ThreadMessage,
  type ThreadUserMessagePart,
} from "@assistant-ui/react";
import type { ThreadMessage as StoredThreadMessage } from "./threads";
import { requireOk } from "./auth";
import { readChatStream, type ServerPart } from "./sse";

type ServerMessage = {
  role: "user" | "assistant";
  content: ServerPart[] | unknown[];
};

function toServerMessages(messages: readonly ThreadMessage[]): ServerMessage[] {
  return messages.flatMap((message) => {
    if (message.role !== "user" && message.role !== "assistant") return [];
    const content: unknown[] = [];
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
          approval: part.approval,
        });
      } else if (part.type === "reasoning") {
        content.push({ type: "reasoning", text: part.text });
      }
    }
    return content.length > 0 ? [{ role: message.role, content }] : [];
  });
}

type UiContent = NonNullable<ChatModelRunResult["content"]>;

// The server owns the tool loop, so one run is one request. A second step in
// the client would replay the same user turn and duplicate write-tool calls.
export const runtimeOptions = {
  maxSteps: 1,
  unstable_enableMessageQueue: true,
} as const;

function toInitialMessages(
  messages: readonly StoredThreadMessage[],
): ThreadMessage[] {
  return messages.map((message): ThreadMessage => {
    const createdAt = new Date(message.created_at);
    if (message.role === "user") {
      const content: ThreadUserMessagePart[] = message.content.flatMap((part) =>
        part.type === "text" ? [{ type: "text" as const, text: part.text }] : [],
      );
      return {
        id: message.id,
        createdAt,
        role: "user",
        content,
        attachments: [],
        metadata: { custom: {} },
      };
    }
    const content: ThreadAssistantMessagePart[] = message.content.map((part) => {
      if (part.type === "tool-call") {
        return {
          type: "tool-call" as const,
          toolCallId: part.toolCallId,
          toolName: part.toolName,
          args: (part.args ?? {}) as Record<string, unknown>,
          argsText: JSON.stringify(part.args ?? {}),
          result: part.result,
          isError: part.isError,
        } as ThreadAssistantMessagePart;
      }
      return part;
    });
    return {
      id: message.id,
      createdAt,
      role: "assistant",
      content,
      status:
        message.status === "complete"
          ? { type: "complete", reason: "stop" }
          : { type: "incomplete", reason: "cancelled" },
      metadata: {
        unstable_state: null,
        unstable_annotations: [],
        unstable_data: [],
        steps: [],
        custom: {},
      },
    };
  });
}

export function useFactoryRuntime(
  threadId: string,
  storedMessages: readonly StoredThreadMessage[] = [],
) {
  const adapter = useMemo<ChatModelAdapter>(
    () => ({
      async *run({ messages, abortSignal }) {
        const response = requireOk(
          await fetch("/api/chat", {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({
              thread_id: threadId,
              messages: toServerMessages(messages),
            }),
            signal: abortSignal,
          }),
        );

        if (!response.ok) {
          const body = (await response.json().catch(() => ({}))) as {
            error?: string;
          };
          throw new Error(
            body.error ?? `the chat request failed (${response.status})`,
          );
        }

        for await (const frame of readChatStream(response)) {
          const content: UiContent = frame.content.map((part) =>
            part.type === "tool-call"
              ? {
                  ...part,
                  argsText: JSON.stringify(part.args ?? {}),
                }
              : part,
          ) as UiContent;
          yield { content };
        }
      },
    }),
    [threadId],
  );

  return useLocalRuntime(adapter, {
    ...runtimeOptions,
    initialMessages: toInitialMessages(storedMessages),
  });
}
