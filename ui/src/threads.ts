import { createAssistantStream } from "assistant-stream";
import { useMemo } from "react";
import {
  useAuiState,
  type RemoteThreadListAdapter,
  type ThreadAssistantMessagePart,
  type ThreadHistoryAdapter,
  type ThreadMessage as UiThreadMessage,
  type ThreadUserMessagePart,
} from "@assistant-ui/react";
import type { ServerPart } from "./sse";

export type Thread = {
  id: string;
  title: string;
  project_id: string | null;
  created_at: string;
  updated_at: string;
};

export type ThreadMessage = {
  id: string;
  thread_id: string;
  role: "user" | "assistant";
  content: ServerPart[];
  status: "complete" | "incomplete";
  created_at: string;
};

export type ThreadDetail = Thread & { messages: ThreadMessage[] };

async function send(path: string, init?: RequestInit): Promise<Response> {
  return fetch(path, init);
}

async function read<T>(response: Response): Promise<T> {
  if (!response.ok) {
    const body = (await response.json().catch(() => ({}))) as {
      error?: string;
    };
    throw new Error(body.error ?? `the request failed (${response.status})`);
  }
  return (await response.json()) as T;
}

export async function listThreads(projectId?: string): Promise<Thread[]> {
  const query = projectId ? `?project_id=${encodeURIComponent(projectId)}` : "";
  return read<Thread[]>(
    await send(`/api/threads${query}`, {
      headers: { accept: "application/json" },
    }),
  );
}

export async function createThread(input: {
  title?: string;
  project_id?: string;
}): Promise<Thread> {
  return read<Thread>(
    await send("/api/threads", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(input),
    }),
  );
}

export async function getThread(id: string): Promise<ThreadDetail> {
  return read<ThreadDetail>(
    await send(`/api/threads/${id}`, {
      headers: { accept: "application/json" },
    }),
  );
}

export async function updateThread(
  id: string,
  patch: { title?: string; project_id?: string },
): Promise<Thread> {
  return read<Thread>(
    await send(`/api/threads/${id}`, {
      method: "PATCH",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(patch),
    }),
  );
}

export async function deleteThread(id: string): Promise<void> {
  const response = await send(`/api/threads/${id}`, { method: "DELETE" });
  if (!response.ok) {
    const body = (await response.json().catch(() => ({}))) as {
      error?: string;
    };
    throw new Error(body.error ?? `the request failed (${response.status})`);
  }
}

function metadata(thread: Thread) {
  return {
    status: "regular" as const,
    remoteId: thread.id,
    title: thread.title,
    lastMessageAt: new Date(thread.updated_at),
    custom: { projectId: thread.project_id },
  };
}

function titleFrom(messages: readonly UiThreadMessage[]): string {
  const first = messages.find((message) => message.role === "user");
  if (!first) return "New conversation";
  const text = first.content.flatMap((part) =>
    part.type === "text" ? [part.text] : [],
  );
  return text.join(" ").split(/\s+/).filter(Boolean).join(" ").slice(0, 60);
}

export function toUiMessages(
  messages: readonly ThreadMessage[],
): UiThreadMessage[] {
  return messages.map((message): UiThreadMessage => {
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
          ...(part.approval ? { approval: part.approval } : {}),
        } as ThreadAssistantMessagePart;
      }
      return part;
    });
    // A reply paused for a decision stays open so its card can still be
    // answered after a reload.
    const pending = content.some(
      (part) =>
        part.type === "tool-call" &&
        part.result === undefined &&
        part.approval !== undefined &&
        part.approval.approved === undefined,
    );
    return {
      id: message.id,
      createdAt,
      role: "assistant",
      content,
      status: pending
        ? { type: "requires-action", reason: "tool-calls" }
        : message.status === "complete"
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

function threadHistory(threadId: string): ThreadHistoryAdapter {
  return {
    scopeId: threadId,
    async load() {
      const detail = await getThread(threadId);
      const messages = toUiMessages(detail.messages);
      let parentId: string | null = null;
      const items = messages.map((message) => {
        const item = { message, parentId };
        parentId = message.id;
        return item;
      });
      return { messages: items, headId: messages.at(-1)?.id ?? null };
    },
    async append() {
      // The chat endpoint writes the active path after each turn.
    },
    async update() {
      // The chat endpoint rewrites the active path after each turn.
    },
    async delete() {
      // Thread deletion removes its messages in the database.
    },
  };
}

/** Per-thread history adapter for `useRemoteThreadListRuntime`. */
export function useThreadAdapters() {
  const remoteId = useAuiState((state) => state.threadListItem.remoteId);
  const history = useMemo(
    () => (remoteId ? threadHistory(remoteId) : null),
    [remoteId],
  );
  return useMemo(() => (history ? { history } : null), [history]);
}

/** assistant-ui thread-list adapter backed by `/api/threads`. */
export function useThreadListAdapter(projectId: string): RemoteThreadListAdapter {
  return useMemo(() => {
    const scope = projectId || undefined;
    return {
      storeKey: `workbench-threads:${projectId || "none"}`,
      async list() {
        const list = await listThreads(scope);
        const scoped = projectId
          ? list
          : list.filter((thread) => thread.project_id === null);
        return { threads: scoped.map(metadata) };
      },
      async fetch(threadId) {
        return metadata(await getThread(threadId));
      },
      async initialize(_threadId, options) {
        const title =
          typeof options?.custom?.title === "string"
            ? options.custom.title
            : undefined;
        const thread = await createThread({
          ...(scope ? { project_id: scope } : {}),
          ...(title ? { title } : {}),
        });
        return { remoteId: thread.id };
      },
      async rename(threadId, title) {
        await updateThread(threadId, { title });
      },
      async archive(threadId) {
        await deleteThread(threadId);
      },
      async delete(threadId) {
        await deleteThread(threadId);
      },
      async generateTitle(threadId, messages) {
        const title = titleFrom(messages);
        await updateThread(threadId, { title });
        return createAssistantStream((controller) => {
          controller.appendText(title);
        });
      },
      unstable_useAdapters: useThreadAdapters,
    };
  }, [projectId]);
}
