import { requireOk } from "./auth";

export type RequestFailure = { id: string; reason: string };

export async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = requireOk(await fetch(path, init));
  const body = (await response.json().catch(() => null)) as
    | (T & { error?: string; failures?: RequestFailure[] })
    | null;
  if (!response.ok) {
    const error = new Error(
      body?.error ?? `request failed (${response.status})`,
    ) as Error & { status: number; failures: RequestFailure[] };
    error.status = response.status;
    error.failures = body?.failures ?? [];
    throw error;
  }
  return body as T;
}
