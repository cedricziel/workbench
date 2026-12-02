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
