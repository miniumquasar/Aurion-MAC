import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ContactRecord } from "./generated/ContactRecord";
import type { ContactState } from "./generated/ContactState";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Form = { contactId: string | undefined; name: string; state: ContactState };

const EMPTY_FORM: Form = { contactId: undefined, name: "", state: "active" };

const STATE_LABEL: Record<ContactState, string> = { active: "Active", archived: "Archived" };

function formOf(contact: ContactRecord): Form {
  return { contactId: contact.contact_id, name: contact.name, state: contact.state };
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
      { command: "save_contact", args: { contact_id: form.contactId, name: form.name, state: form.state } },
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
    <main className="screen" hidden={!active} onKeyDown={onScreenKeyDown}>
      <h1 id={titleId} tabIndex={-1}>
        Contacts
      </h1>
      <p className="summary">
        Enter on a row loads the contact into the form. Ctrl+S saves, Ctrl+N starts a new contact. A contact
        is archived, never deleted.
      </p>
      <Notices notice={notice} />

      <form className="panel" onSubmit={onSubmit} aria-labelledby="contact-form-title">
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
        </div>
        <div className="actions">
          <button type="submit" className="primary" disabled={busy}>
            Save <kbd>Ctrl+S</kbd>
          </button>
          <button type="button" onClick={startNew}>
            New contact <kbd>Ctrl+N</kbd>
          </button>
        </div>
      </form>

      <h2 id="contacts-title">Contacts</h2>
      {contacts.length === 0 ? (
        <p className="summary">No contacts yet.</p>
      ) : (
        <table aria-labelledby="contacts-title">
          <thead>
            <tr>
              <th scope="col">Name</th>
              <th scope="col">Status</th>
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
                <td>{contact.version}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </main>
  );
}
