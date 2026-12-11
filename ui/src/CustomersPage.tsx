import { useCallback, useEffect, useMemo, useState, type FormEvent } from "react";
import { getBoard, type Board } from "./board";
import {
  createCustomerSheet,
  getCustomerIntakeProfile,
  listCustomerContacts,
  listCustomerIntakes,
  listCustomerSheets,
  revokeCustomerSheet,
  saveCustomerContact,
  setCustomerIntakeProfile,
  type CustomerContact,
  type CustomerIntakeProfile,
  type CustomerIntakeResult,
  type CustomerSheet,
} from "./customers";
import { useShell } from "./shell";

type OnceLink = { sheetId: string; token: string; expiresAt: string };

function displayDate(value: string): string {
  return new Date(value).toLocaleString();
}

function contactName(contact: CustomerContact | undefined): string {
  return contact?.label?.trim() || "Unlabeled contact";
}

export function CustomersPage({
  onOpenDecision,
}: {
  onOpenDecision?: (decisionId: string) => void;
}) {
  const { projectId } = useShell();
  const [contacts, setContacts] = useState<CustomerContact[]>([]);
  const [sheets, setSheets] = useState<CustomerSheet[]>([]);
  const [intakes, setIntakes] = useState<CustomerIntakeResult[]>([]);
  const [profile, setProfile] = useState<CustomerIntakeProfile | null>(null);
  const [board, setBoard] = useState<Board | null>(null);
  const [label, setLabel] = useState("");
  const [language, setLanguage] = useState("en");
  const [requiredFields, setRequiredFields] = useState("");
  const [selectedContact, setSelectedContact] = useState("");
  const [selectedDecisions, setSelectedDecisions] = useState<string[]>([]);
  const [linkOnce, setLinkOnce] = useState<OnceLink | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [editing, setEditing] = useState<string | null>(null);

  const decisionItems = useMemo(
    () =>
      (board?.stages.flatMap((stage) => stage.items) ?? []).filter(
        (item) =>
          item.decision?.audience === "customer" &&
          item.decision.answer_state === "open",
      ),
    [board],
  );

  const refresh = useCallback(async () => {
    if (!projectId) return;
    setError(null);
    try {
      const [nextContacts, nextSheets, nextIntakes, nextBoard] =
        await Promise.all([
          listCustomerContacts(projectId),
          listCustomerSheets(projectId),
          listCustomerIntakes(projectId),
          getBoard(projectId),
        ]);
      setContacts(nextContacts);
      setSheets(nextSheets);
      setIntakes(nextIntakes);
      setBoard(nextBoard);
      setSelectedContact((current) =>
        nextContacts.some((contact) => contact.id === current)
          ? current
          : (nextContacts[0]?.id ?? ""),
      );
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not load customer data.");
    }
    try {
      const nextProfile = await getCustomerIntakeProfile(projectId);
      setProfile(nextProfile);
      setRequiredFields(nextProfile.required_fields.join(", "));
    } catch (failure) {
      if ((failure as Error & { status?: number }).status === 404) {
        setProfile(null);
        setRequiredFields("");
      } else {
        setError(failure instanceof Error ? failure.message : "Could not load the intake profile.");
      }
    }
  }, [projectId]);

  useEffect(() => {
    setLinkOnce(null);
    void refresh();
  }, [refresh]);

  const submitContact = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const contact = await saveCustomerContact(projectId, {
        label: label.trim() || null,
        language_tag: language.trim(),
      });
      setContacts((current) => [...current.filter((item) => item.id !== contact.id), contact]);
      setSelectedContact(contact.id);
      setLabel("");
      setLanguage("en");
      setStatus("Customer contact saved.");
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not save the contact.");
    } finally {
      setBusy(false);
    }
  };

  const updateContact = async (contact: CustomerContact, event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = new FormData(event.currentTarget);
    setBusy(true);
    setError(null);
    try {
      const updated = await saveCustomerContact(
        projectId,
        {
          label: String(form.get("label") ?? "").trim() || null,
          language_tag: String(form.get("language_tag") ?? "").trim(),
        },
        contact.id,
      );
      setContacts((current) => current.map((item) => item.id === updated.id ? updated : item));
      setEditing(null);
      setStatus("Customer contact updated.");
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not update the contact.");
    } finally {
      setBusy(false);
    }
  };

  const saveProfile = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    setError(null);
    try {
      const fields = requiredFields.split(",").map((field) => field.trim()).filter(Boolean);
      const nextProfile = await setCustomerIntakeProfile(projectId, fields);
      setProfile(nextProfile);
      setRequiredFields(nextProfile.required_fields.join(", "));
      setStatus("Intake profile saved.");
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not save the intake profile.");
    } finally {
      setBusy(false);
    }
  };

  const createSheet = async (event: FormEvent) => {
    event.preventDefault();
    if (!selectedContact || selectedDecisions.length === 0) return;
    setBusy(true);
    setError(null);
    try {
      const created = await createCustomerSheet(projectId, {
        contact_id: selectedContact,
        decision_ids: selectedDecisions,
        intake_profile_id: profile?.id ?? null,
      });
      setSheets((current) => [created.sheet, ...current]);
      setLinkOnce({
        sheetId: created.sheet.id,
        token: created.token,
        expiresAt: created.sheet.expires_at,
      });
      setSelectedDecisions([]);
      setStatus("Customer sheet created. Copy this link now; it is shown only once.");
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not create the customer sheet.");
    } finally {
      setBusy(false);
    }
  };

  const revoke = async (sheet: CustomerSheet) => {
    setBusy(true);
    setError(null);
    try {
      await revokeCustomerSheet(projectId, sheet.id);
      setLinkOnce((current) => current?.sheetId === sheet.id ? null : current);
      await refresh();
      setStatus("Customer sheet link revoked.");
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : "Could not revoke the link.");
    } finally {
      setBusy(false);
    }
  };

  if (!projectId) {
    return <div className="page"><div className="empty"><h2>Customers</h2><p>Select a project to manage customer questions and intake.</p></div></div>;
  }

  return (
    <div className="page customer-page">
      <div className="page-head"><div><h2>Customers</h2><p className="muted">Manage customer contacts, question sheets, and intake evidence.</p></div><button type="button" className="ghost" onClick={() => void refresh()}>Refresh</button></div>
      {error ? <p className="banner" role="alert">{error}</p> : null}
      {status ? <p className="banner" role="status">{status}</p> : null}

      <section className="panel customer-section" aria-labelledby="customer-contacts-heading">
        <h3 id="customer-contacts-heading">Customer contacts</h3>
        {contacts.length ? <ul className="customer-contact-list">{contacts.map((contact) => <li key={contact.id}>
          {editing === contact.id ? <form className="customer-inline-form" onSubmit={(event) => void updateContact(contact, event)}>
            <label>Contact label<input name="label" defaultValue={contact.label ?? ""} /></label>
            <label>Preferred language<input name="language_tag" defaultValue={contact.language_tag} required /></label>
            <button type="submit" disabled={busy}>Save</button>
            <button type="button" className="ghost" onClick={() => setEditing(null)}>Cancel</button>
          </form> : <div className="customer-contact-row"><span>{contactName(contact)} · {contact.language_tag}</span><button type="button" className="ghost" onClick={() => setEditing(contact.id)}>Edit</button></div>}
        </li>)}</ul> : <p className="muted">No customer contacts yet.</p>}
        <form className="customer-form" onSubmit={(event) => void submitContact(event)}>
          <label>Contact label<input value={label} onChange={(event) => setLabel(event.target.value)} /></label>
          <label>Preferred language<input value={language} onChange={(event) => setLanguage(event.target.value)} required /></label>
          <button type="submit" disabled={busy || !language.trim()}>Add contact</button>
        </form>
      </section>

      <section className="panel customer-section" aria-labelledby="customer-intake-heading">
        <h3 id="customer-intake-heading">Intake profile</h3>
        <form className="customer-form" onSubmit={(event) => void saveProfile(event)}>
          <label>Required fields<input aria-label="Required fields" value={requiredFields} onChange={(event) => setRequiredFields(event.target.value)} placeholder="name, email" /></label>
          <button type="submit" disabled={busy}>Save intake profile</button>
        </form>
        {profile ? <p className="muted">Required fields: {profile.required_fields.join(", ") || "none"}</p> : <p className="muted">No intake profile configured.</p>}
      </section>

      <section className="panel customer-section" aria-labelledby="customer-sheet-create-heading">
        <h3 id="customer-sheet-create-heading">Create a customer sheet</h3>
        {!decisionItems.length ? <p className="muted">No open customer decisions are available.</p> : <form onSubmit={(event) => void createSheet(event)}>
          <label>Customer contact<select value={selectedContact} onChange={(event) => setSelectedContact(event.target.value)} required>
            <option value="">Select a contact</option>{contacts.map((contact) => <option key={contact.id} value={contact.id}>{contactName(contact)} · {contact.language_tag}</option>)}
          </select></label>
          <fieldset><legend>Questions</legend>{decisionItems.map((item) => <label className="customer-choice" key={item.id}>
            <input aria-label={item.decision!.question} type="checkbox" checked={selectedDecisions.includes(item.id)} onChange={(event) => setSelectedDecisions((current) => event.target.checked ? [...current, item.id] : current.filter((id) => id !== item.id))} />
            <span>{item.decision!.question}</span>
          </label>)}</fieldset>
          <button type="submit" disabled={busy || !selectedContact || !selectedDecisions.length}>Create customer sheet</button>
        </form>}
        {linkOnce ? <div className="customer-once-link" role="alert">
          <strong>One-time customer link</strong>
          <p>Copy this link now. Reopening the sheet will never reveal it again.</p>
          <label>Customer link<input readOnly value={`${window.location.origin}/customer/sheets/${encodeURIComponent(linkOnce.token)}`} onFocus={(event) => event.currentTarget.select()} /></label>
          <a href={`/customer/sheets/${encodeURIComponent(linkOnce.token)}`} target="_blank" rel="noreferrer">Open customer sheet</a>
          <p>Expires {displayDate(linkOnce.expiresAt)}</p>
        </div> : null}
      </section>

      <section className="panel customer-section" aria-labelledby="customer-sheets-heading">
        <h3 id="customer-sheets-heading">Customer sheets</h3>
        {sheets.length ? <ul className="customer-sheet-list">{sheets.map((sheet) => {
          const answered = sheet.decisions.filter((decision) => decision.answer_state === "answered").length;
          return <li key={sheet.id}>
            <div><strong>Customer sheet</strong><p>{contactName(contacts.find((contact) => contact.id === sheet.contact_id))} · {sheet.language_tag}</p></div>
            <dl className="meta"><dt>Status</dt><dd>{sheet.link_status}</dd><dt>Expires</dt><dd>{displayDate(sheet.expires_at)}</dd><dt>Questions</dt><dd>{answered}/{sheet.decisions.length} answered</dd></dl>
            <ul>{sheet.decisions.map((decision) => <li key={decision.decision_id}>{decision.question} · {decision.answer_state ?? "open"}</li>)}</ul>
            {sheet.link_status === "active" ? <button type="button" className="ghost" disabled={busy} onClick={() => void revoke(sheet)}>Revoke link</button> : null}
          </li>;
        })}</ul> : <p className="muted">No customer sheets yet.</p>}
      </section>

      <section className="panel customer-section" aria-labelledby="customer-intakes-heading">
        <h3 id="customer-intakes-heading">Intake status</h3>
        {intakes.length ? <ul className="customer-sheet-list">{intakes.map((intake) => <li key={intake.id}>
          <strong>Intake {intake.id}</strong><p>Submitted {displayDate(intake.submitted_at)} · {intake.row_count} rows</p>
          <p>Header: {intake.header.join(", ") || "none"}</p>
          <p>Missing fields: {intake.gaps.map((gap) => gap.field).join(", ") || "none"}</p>
          <p>Digest: <code>{intake.content_digest}</code></p>
          {intake.gaps.map((gap) => <button type="button" className="ghost" key={`${gap.field}-${gap.decision_id}`} onClick={() => onOpenDecision?.(gap.decision_id)}>Review gap: {gap.field}</button>)}
        </li>)}</ul> : <p className="muted">No customer intake submissions yet.</p>}
      </section>
    </div>
  );
}
