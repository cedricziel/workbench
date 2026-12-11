import { request } from "./api";

export type CustomerContact = {
  id: string;
  project_id: string;
  label: string | null;
  language_tag: string;
  created_at: string;
  updated_at: string;
};

export type CustomerSheetDecision = {
  decision_id: string;
  question: string;
  options: { value: string; label: string }[];
  default_applied: string | null;
  answer_state: "open" | "answered" | null;
};

export type CustomerSheet = {
  id: string;
  project_id: string;
  contact_id: string;
  language_tag: string;
  decisions: CustomerSheetDecision[];
  intake_profile_id: string | null;
  created_at: string;
  expires_at: string;
  link_status: "active" | "revoked" | "expired" | "unissued";
};

export type CustomerIntakeProfile = {
  id: string;
  project_id: string;
  required_fields: string[];
  updated_at: string;
};

export type CustomerIntakeResult = {
  id: string;
  project_id: string;
  sheet_id: string | null;
  profile_id: string;
  submitted_at: string;
  content_digest: string;
  header: string[];
  row_count: number;
  decision_ids: string[];
  missing_fields: string[];
};

const projectPath = (projectId: string) =>
  `/api/projects/${encodeURIComponent(projectId)}`;

export function listCustomerContacts(projectId: string): Promise<CustomerContact[]> {
  return request(`${projectPath(projectId)}/customer-contacts`);
}

export function saveCustomerContact(
  projectId: string,
  input: { label: string | null; language_tag: string },
  contactId?: string,
): Promise<CustomerContact> {
  return request(
    contactId
      ? `${projectPath(projectId)}/customer-contacts/${encodeURIComponent(contactId)}`
      : `${projectPath(projectId)}/customer-contacts`,
    {
      method: contactId ? "PATCH" : "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(input),
    },
  );
}

export function listCustomerSheets(projectId: string): Promise<CustomerSheet[]> {
  return request(`${projectPath(projectId)}/customer-sheets`);
}

export function createCustomerSheet(
  projectId: string,
  input: { contact_id: string; decision_ids: string[]; intake_profile_id: string | null },
): Promise<{ sheet: CustomerSheet; token: string }> {
  return request(`${projectPath(projectId)}/customer-sheets`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
}

export function revokeCustomerSheet(projectId: string, sheetId: string): Promise<{ revoked: boolean }> {
  return request(`${projectPath(projectId)}/customer-sheets/${encodeURIComponent(sheetId)}/revoke`, {
    method: "POST",
  });
}

export function getCustomerIntakeProfile(projectId: string): Promise<CustomerIntakeProfile> {
  return request(`${projectPath(projectId)}/customer-intake/profile`);
}

export function setCustomerIntakeProfile(
  projectId: string,
  required_fields: string[],
): Promise<CustomerIntakeProfile> {
  return request(`${projectPath(projectId)}/customer-intake/profile`, {
    method: "PUT",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ required_fields }),
  });
}

export function listCustomerIntakes(projectId: string): Promise<CustomerIntakeResult[]> {
  return request(`${projectPath(projectId)}/customer-intakes`);
}
