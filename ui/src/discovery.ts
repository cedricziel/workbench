import { requireOk } from "./auth";

export type Persona = {
  id: string;
  name: string;
  role: string;
  version: number;
};

export type RosterEntry = {
  persona_id: string;
  persona_version: number;
  persona: Persona & { goals: string[]; pains: string[]; constraints: string[] };
};

export type UserStory = {
  id: string;
  persona_id: string;
  title: string;
  as_a: string;
  i_want: string;
  so_that: string;
  acceptance_criteria: string[];
  priority: "must" | "should" | "could";
};

export type Job = {
  id: string;
  persona_id: string | null;
  situation: string;
  motivation: string;
  outcome: string;
  workaround: string | null;
};

export type DiscoveryRevision = {
  counter: number;
  snapshot: { roster: RosterEntry[]; stories: UserStory[]; jobs: Job[] };
  created_at: string;
  approved_by: string | null;
  approved_at: string | null;
};

export type DiscoveryView = {
  roster: RosterEntry[];
  stories: UserStory[];
  jobs: Job[];
  newest_revision: DiscoveryRevision | null;
  newest_approved_revision: DiscoveryRevision | null;
};

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null;
}

async function request<T>(path: string, init?: RequestInit): Promise<T> {
  const response = requireOk(await fetch(path, init));
  const body = (await response.json().catch(() => null)) as
    (T & { error?: string }) | null;
  if (!response.ok) {
    throw new Error(
      body && typeof body.error === "string"
        ? body.error
        : `request failed (${response.status})`,
    );
  }
  return body as T;
}

export function getDiscovery(projectId: string): Promise<DiscoveryView> {
  return request<DiscoveryView>(`/api/projects/${projectId}/discovery`);
}

export function listPersonas(orgId: string): Promise<Persona[]> {
  return request<Persona[]>(`/api/orgs/${orgId}/personas`);
}

export async function approveDiscovery(
  projectId: string,
): Promise<{ revision: DiscoveryRevision; created: boolean }> {
  const response = requireOk(
    await fetch(`/api/projects/${projectId}/discovery/revisions`, {
      method: "POST",
    }),
  );
  const body = (await response.json().catch(() => null)) as
    | (DiscoveryRevision & { error?: string })
    | null;
  if (!response.ok) {
    throw new Error(
      body && typeof body.error === "string"
        ? body.error
        : `request failed (${response.status})`,
    );
  }
  if (!isRecord(body) || typeof body.counter !== "number") {
    throw new Error("approval returned an invalid revision");
  }
  return { revision: body as DiscoveryRevision, created: response.status === 201 };
}

function rosterContent(roster: RosterEntry[]) {
  return roster.map((entry) => ({
    id: entry.persona_id,
    version: entry.persona_version,
    name: entry.persona.name,
    role: entry.persona.role,
    goals: entry.persona.goals,
    pains: entry.persona.pains,
    constraints: entry.persona.constraints,
  })).sort((left, right) => left.id.localeCompare(right.id));
}

function storyContent(stories: UserStory[]) {
  return stories.map(({ id, persona_id, title, as_a, i_want, so_that, acceptance_criteria, priority }) =>
    ({ id, persona_id, title, as_a, i_want, so_that, acceptance_criteria, priority }),
  ).sort((left, right) => left.id.localeCompare(right.id));
}

function jobContent(jobs: Job[]) {
  return jobs.map(({ id, persona_id, situation, motivation, outcome, workaround }) =>
    ({ id, persona_id, situation, motivation, outcome, workaround }),
  ).sort((left, right) => left.id.localeCompare(right.id));
}

export function isUnapproved(view: DiscoveryView): boolean {
  const approved = view.newest_approved_revision?.snapshot;
  if (!approved) return view.roster.length + view.stories.length + view.jobs.length > 0;
  return JSON.stringify({
    roster: rosterContent(view.roster),
    stories: storyContent(view.stories),
    jobs: jobContent(view.jobs),
  }) !== JSON.stringify({
    roster: rosterContent(approved.roster),
    stories: storyContent(approved.stories),
    jobs: jobContent(approved.jobs),
  });
}
