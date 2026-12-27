import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ContactRecord } from "./generated/ContactRecord";
import type { ContactState } from "./generated/ContactState";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Form = {
  contactId: string | undefined;
  name: string;
  state: ContactState;
  country: string;
  taxIdentifier: string;
  // unchecked, syntax_valid or validated:YYYY-MM-DD: set by a person (S10).
  identifierState: string;
  partyKind: string;
};

const EMPTY_FORM: Form = {
  contactId: undefined,
  name: "",
  state: "active",
  country: "",
  taxIdentifier: "",
  identifierState: "unchecked",
  partyKind: "business",
};

const STATE_LABEL: Record<ContactState, string> = { active: "Active", archived: "Archived" };

function formOf(contact: ContactRecord): Form {
  return {
    contactId: contact.contact_id,
    name: contact.name,
    state: contact.state,
    country: contact.country ?? "",
    taxIdentifier: contact.tax_identifier ?? "",
    identifierState: contact.tax_identifier_state,
    partyKind: contact.party_kind,
  };
}

// The Contacts screen: the customers, and one form that creates a contact or
// saves a new version of the one loaded into it. A contact is archived,
// never deleted.
export function ContactsScreen({ active, titleId }: ScreenProps) {
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [form, setForm] = useState<Form>(EMPTY_FORM);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_contacts", args: {} }, "contact_list");
    if (reply.ok) {
      setContacts(reply.value);
      return reply.value;
    }
    setNotice({ kind: "refused", code: reply.code });
    return undefined;
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const save = async () => {
    // One save at a time: the ref, not the state, is the guard, because two
    // key presses can arrive before React renders the new state.
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    const done = () => {
      inFlight.current = false;
      setBusy(false);
    };
    const reply = await send(
      {
        command: "save_contact",
        args: {
          contact_id: form.contactId,
          name: form.name,
          state: form.state,
          country: form.country === "" ? undefined : form.country,
          tax_identifier: form.taxIdentifier === "" ? undefined : form.taxIdentifier,
          tax_identifier_state: form.identifierState,
          party_kind: form.partyKind,
        },
      },
      "master_data_receipt",
    );
    if (!reply.ok) {
      done();
      setNotice({ kind: "refused", code: reply.code });
      return;
    }
    setNotice({ kind: "done", text: `Saved contact ${form.name}, version ${reply.value.version}, ${form.state}.` });
    const listed = await reload();
    // The receipt names the contact as contact:<id>.
    const id = reply.value.object_ref.replace("contact:", "");
    const saved = listed?.find((contact) => contact.contact_id === id);
    if (saved !== undefined) {
      setForm(formOf(saved));
    }
    done();
  };

  // The check reads the saved contact, so it is offered only while the form
  // shows that contact's saved identifier, and only when there is one.
  const loaded = contacts.find((contact) => contact.contact_id === form.contactId);
  const checkable = loaded !== undefined && form.taxIdentifier !== "" && loaded.tax_identifier === form.taxIdentifier;

  const check = async () => {
    if (inFlight.current || loaded === undefined) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send(
        { command: "check_party_identifier", args: { contact_id: loaded.contact_id } },
        "party_identifier",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      const answer = reply.value;
      const verdict =
        answer.check === "syntax_valid"
          ? "it looks right. Only how it is written was checked, offline."
          : `refused, ${answer.reason ?? "no reason given"}.`;
      const saved = answer.saved ? " A new version of the contact was saved with the new identifier state." : "";
      setNotice({ kind: "done", text: `Checked the tax identifier of contact ${loaded.name}: ${verdict}${saved}` });
      await reload();
      // Only the state moves: other unsaved edits in the form stay.
      setForm((current) =>
        current.contactId === loaded.contact_id ? { ...current, identifierState: answer.tax_identifier_state } : current,
      );
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void save();
  };

  const startNew = () => {
    setForm(EMPTY_FORM);
    document.getElementById("contact-name")?.focus();
  };

  const onScreenKeyDown = (event: KeyboardEvent) => {
    if (!(event.ctrlKey || event.metaKey)) {
      return;
    }
    const key = event.key.toLowerCase();
    if (key !== "s" && key !== "n") {
      return;
    }
    event.preventDefault();
    if (event.repeat) {
      return;
    }
    if (key === "s") {
      void save();
    } else {
      startNew();
    }
  };

  const load = (contact: ContactRecord) => {
    setForm(formOf(contact));
    setNotice({ kind: "done", text: `Loaded contact ${contact.name} into the form.` });
    document.getElementById("contact-name")?.focus();
  };

  return (
    <main className="screen screen-wide" hidden={!active} onKeyDown={onScreenKeyDown}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Contacts
        </h1>
        <span className="status status-pending">{contacts.length} contacts</span>
      </header>
      <p className="summary">
        Enter on a row loads the contact into the form. Ctrl+S saves, Ctrl+N starts a new contact. Check tax
        identifier checks how the saved identifier is written, offline; save a changed identifier first. A contact
        is archived, never deleted.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
      <section className="pane" aria-labelledby="contacts-title">
      <div className="pane-body">
        <h2 id="contacts-title">Contacts</h2>
      </div>
      {contacts.length === 0 ? (
        <p className="pane-empty">No contacts yet.</p>
      ) : (
        <table aria-labelledby="contacts-title">
          <thead>
            <tr>
              <th scope="col">Name</th>
              <th scope="col">Status</th>
              <th scope="col">Country</th>
              <th scope="col">Tax identifier</th>
              <th scope="col">Version</th>
            </tr>
          </thead>
          <tbody>
            {contacts.map((contact) => (
              <tr
                key={contact.contact_id}
                tabIndex={0}
                className={contact.contact_id === form.contactId ? "row-action row-current" : "row-action"}
                onClick={() => load(contact)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    load(contact);
                  }
                }}
              >
                <th scope="row">{contact.name}</th>
                <td>{STATE_LABEL[contact.state]}</td>
                <td>{contact.country ?? ""}</td>
                <td>{contact.tax_identifier ?? ""} ({contact.tax_identifier_state})</td>
                <td>{contact.version}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      </section>

      <aside className="pane pane-detail" aria-label="The contact form">
      <form className="pane-body" onSubmit={onSubmit} aria-labelledby="contact-form-title">
        <h2 id="contact-form-title">{form.contactId === undefined ? "New contact" : `Edit contact ${form.name}`}</h2>
        <div className="fields">
          <label className="wide">
            Name
            <input
              id="contact-name"
              value={form.name}
              onChange={(event) => setForm({ ...form, name: event.target.value })}
              autoComplete="off"
              required
            />
          </label>
          <label>
            Status
            <select value={form.state} onChange={(event) => setForm({ ...form, state: event.target.value as ContactState })}>
              <option value="active">Active</option>
              <option value="archived">Archived</option>
            </select>
          </label>
          <label>
            Country
            <input
              id="contact-country"
              value={form.country}
              onChange={(event) => setForm({ ...form, country: event.target.value })}
              placeholder="GB"
              autoComplete="off"
            />
          </label>
          <label>
            Tax identifier
            <input
              id="contact-tax-identifier"
              value={form.taxIdentifier}
              onChange={(event) => setForm({ ...form, taxIdentifier: event.target.value })}
              autoComplete="off"
            />
          </label>
          <label>
            Identifier state
            <select value={form.identifierState.startsWith("validated:") ? "validated" : form.identifierState} onChange={(event) => setForm({ ...form, identifierState: event.target.value === "validated" ? "validated:" + new Date().toISOString().slice(0, 10) : event.target.value })}>
              <option value="unchecked">Not checked</option>
              <option value="syntax_valid">Looks right</option>
              <option value="validated">Validated today</option>
            </select>
          </label>
          <label>
            Business or consumer
            <select value={form.partyKind} onChange={(event) => setForm({ ...form, partyKind: event.target.value })}>
              <option value="business">Business</option>
              <option value="consumer">Consumer</option>
            </select>
          </label>
        </div>
        <div className="actions">
          <button type="submit" className="primary" disabled={busy}>
            Save <kbd>Ctrl+S</kbd>
          </button>
          <button type="button" onClick={startNew}>
            New contact <kbd>Ctrl+N</kbd>
          </button>
          <button type="button" onClick={() => void check()} disabled={busy || !checkable}>
            Check tax identifier
          </button>
        </div>
      </form>
      </aside>
      </div>
    </main>
  );
}
