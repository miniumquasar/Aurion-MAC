import { useCallback, useEffect, useRef, useState } from "react";
import type { KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { BankLineRecord } from "./generated/BankLineRecord";
import type { ContactRecord } from "./generated/ContactRecord";
import type { TaxCodeRecord } from "./generated/TaxCodeRecord";
import type { TrackingCategoryRecord } from "./generated/TrackingCategoryRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// What the person has typed on one row. Everything is text: an account code, a tax code
// name, a contact name, tracking value names joined with "+", and a narrative. A dash or
// an empty cell means none.
type Cells = { account: string; tax: string; contact: string; tracking: string; narrative: string };

type Row = {
  line: BankLineRecord;
  cells: Cells;
  // The key of this line's posting call: a second Enter on a line whose first answer was
  // lost returns the first receipt instead of posting twice.
  key: string;
  state: { kind: "open" } | { kind: "posted"; text: string } | { kind: "refused"; text: string };
};

const EMPTY: Cells = { account: "", tax: "", contact: "", tracking: "", narrative: "" };
const FIELDS = ["account", "tax", "contact", "tracking", "narrative"] as const;

const none = (text: string) => text.trim() === "" || text.trim() === "-";

// The Batch coding grid: every unmatched line of a bank account is a row. Type the
// account code, the tax code, the contact, the tracking values and a narrative; Enter
// posts the row as a bank spend or receipt and moves to the next open row. Ctrl+D fills
// the account, tax code, contact and tracking of the row above, so a run of alike lines
// takes one key each. The screen reads names and codes; the kernel does the tax and the
// money.
export function BatchCodingScreen({ active, titleId }: ScreenProps) {
  const [banks, setBanks] = useState<AccountRecord[]>([]);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [taxCodes, setTaxCodes] = useState<TaxCodeRecord[]>([]);
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [tracking, setTracking] = useState<TrackingCategoryRecord[]>([]);
  const [bankId, setBankId] = useState("");
  const [rows, setRows] = useState<Row[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const loadReference = useCallback(async () => {
    const [accountReply, taxReply, contactReply, trackingReply] = await Promise.all([
      send({ command: "list_accounts", args: {} }, "account_list"),
      send({ command: "list_tax_codes", args: {} }, "tax_code_list"),
      send({ command: "list_contacts", args: {} }, "contact_list"),
      send({ command: "list_tracking", args: {} }, "tracking_list"),
    ]);
    if (accountReply.ok) {
      setBanks(accountReply.value.filter((account) => account.active && account.flags.includes("control_bank")));
      setAccounts(accountReply.value.filter((account) => account.active && !account.flags.includes("control_bank")));
    }
    if (taxReply.ok) {
      setTaxCodes(taxReply.value.filter((code) => code.state === "active"));
    }
    if (contactReply.ok) {
      setContacts(contactReply.value.filter((contact) => contact.state === "active"));
    }
    if (trackingReply.ok) {
      setTracking(trackingReply.value);
    }
  }, []);

  const loadLines = useCallback(async (bank: string) => {
    if (bank === "") {
      setRows([]);
      return;
    }
    const reply = await send({ command: "list_statement_lines", args: { bank_account: bank, state: "unmatched" } }, "statement_line_list");
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setRows(reply.value.map((line) => ({ line, cells: EMPTY, key: crypto.randomUUID(), state: { kind: "open" } })));
  }, []);

  useEffect(() => {
    if (active) {
      void loadReference();
    }
  }, [active, loadReference]);

  const chooseBank = (id: string) => {
    setBankId(id);
    setNotice(NO_NOTICE);
    void loadLines(id);
  };

  const cellId = (index: number, field: (typeof FIELDS)[number]) => `batch-${field}-${index}`;

  const focusCell = (index: number, field: (typeof FIELDS)[number] = "account") => {
    document.getElementById(cellId(index, field))?.focus();
  };

  const setCell = (index: number, field: (typeof FIELDS)[number], value: string) => {
    setRows((current) => current.map((row, at) => (at === index ? { ...row, cells: { ...row.cells, [field]: value } } : row)));
  };

  // The account, tax code, contact and tracking strings of the row above, and nothing else.
  const repeatAbove = (index: number) => {
    if (index === 0) {
      setNotice({ kind: "refused", code: "NothingAbove" });
      return;
    }
    setRows((current) =>
      current.map((row, at) => {
        if (at !== index || row.state.kind === "posted") {
          return row;
        }
        const above = current[index - 1].cells;
        return { ...row, cells: { ...row.cells, account: above.account, tax: above.tax, contact: above.contact, tracking: above.tracking } };
      }),
    );
  };

  // Reads the typed names into ids. A name no one carries is a refusal on the row, so
  // nothing is sent.
  const resolve = (cells: Cells): { ok: true; account: string; tax: string; contact?: string; tracking: string[] } | { ok: false; text: string } => {
    const account = accounts.find((candidate) => candidate.code === cells.account.trim());
    if (account === undefined) {
      return { ok: false, text: `No active account has the code "${cells.account.trim()}".` };
    }
    const wantedTax = cells.tax.trim().toLowerCase();
    const tax = taxCodes.find((candidate) => candidate.name.toLowerCase() === wantedTax);
    if (tax === undefined) {
      return { ok: false, text: `No active tax code is named "${cells.tax.trim()}".` };
    }
    let contactId: string | undefined;
    if (!none(cells.contact)) {
      const wanted = cells.contact.trim().toLowerCase();
      const contact = contacts.find((candidate) => candidate.name.toLowerCase() === wanted);
      if (contact === undefined) {
        return { ok: false, text: `No active contact is named "${cells.contact.trim()}".` };
      }
      contactId = contact.contact_id;
    }
    const values: string[] = [];
    if (!none(cells.tracking)) {
      for (const part of cells.tracking.split("+")) {
        const wanted = part.trim().toLowerCase();
        const found = tracking
          .filter((category) => category.active)
          .flatMap((category) => category.values)
          .filter((value) => value.active && value.name.toLowerCase() === wanted);
        if (found.length !== 1) {
          return { ok: false, text: `"${part.trim()}" is not one active tracking value.` };
        }
        values.push(found[0].value_id);
      }
    }
    return { ok: true, account: account.account_id, tax: tax.tax_code_id, contact: contactId, tracking: values };
  };

  const nextOpen = (from: number) => rows.findIndex((row, at) => at > from && row.state.kind !== "posted");

  const codeRow = async (index: number) => {
    if (inFlight.current) {
      return;
    }
    const row = rows[index];
    if (row === undefined || row.state.kind === "posted") {
      return;
    }
    const resolved = resolve(row.cells);
    if (!resolved.ok) {
      setRows((current) => current.map((entry, at) => (at === index ? { ...entry, state: { kind: "refused", text: resolved.text } } : entry)));
      setNotice({ kind: "refused", code: "ShapeInvalid", detail: resolved.text });
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send(
        {
          command: "code_statement_line",
          args: {
            line_id: row.line.line_id,
            account_id: resolved.account,
            tax_code_id: resolved.tax,
            contact_id: resolved.contact,
            narrative: row.cells.narrative.trim() === "" ? row.line.description : row.cells.narrative.trim(),
            tracking: resolved.tracking,
            idempotency_key: row.key,
          },
        },
        "coding_receipt",
      );
      if (!reply.ok) {
        const text = `${reply.code}${reply.detail !== undefined && reply.detail !== reply.code ? ` (${reply.detail})` : ""}`;
        setRows((current) => current.map((entry, at) => (at === index ? { ...entry, state: { kind: "refused", text } } : entry)));
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      const commit = reply.value.commit;
      const number = `${commit.journal_code}-${commit.number_prefix === undefined ? "" : `${commit.number_prefix}-`}${commit.number}`;
      setRows((current) => current.map((entry, at) => (at === index ? { ...entry, state: { kind: "posted", text: `Posted ${number}` } } : entry)));
      setNotice({ kind: "done", text: `Posted ${number} for the line of ${row.line.amount}.` });
      const next = nextOpen(index);
      if (next >= 0) {
        // The next render has the row; focus after it paints.
        window.setTimeout(() => focusCell(next), 0);
      }
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  // Enter codes the row. Ctrl+D repeats the row above. The Alt keys belong to the screen
  // switcher, so neither key collides with it.
  const onRowKeyDown = (event: KeyboardEvent, index: number) => {
    if (event.key === "Enter" && !event.shiftKey && !event.altKey && !event.ctrlKey && !event.metaKey) {
      event.preventDefault();
      void codeRow(index);
    } else if (event.code === "KeyD" && event.ctrlKey && !event.altKey && !event.metaKey && !event.shiftKey) {
      event.preventDefault();
      repeatAbove(index);
    }
  };

  const posted = rows.filter((row) => row.state.kind === "posted").length;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Batch coding
        </h1>
        <label className="page-head-field">
          <span className="visually-hidden">Bank account</span>
          <select id="batch-bank" value={bankId} onChange={(event) => chooseBank(event.target.value)}>
            <option value="">Choose a bank account</option>
            {banks.map((account) => (
              <option key={account.account_id} value={account.account_id}>
                {account.code} {account.name}
              </option>
            ))}
          </select>
        </label>
        <button type="button" onClick={() => void loadLines(bankId)} disabled={busy || bankId === ""}>
          Reload lines
        </button>
        <span className={rows.length > 0 && posted === rows.length ? "status status-pass" : "status status-pending"}>
          {rows.length === 0 ? "No lines" : `${posted} of ${rows.length} posted`}
        </span>
      </header>
      <p className="summary">
        Every line of the bank account that no document covers is a row. Type the account code, the tax code name, the
        contact name, tracking values joined with + (for example North+P1) and a narrative; a dash or an empty cell means
        none. <kbd>Enter</kbd> posts the row and moves to the next open row. <kbd>Ctrl+D</kbd> fills the account, tax
        code, contact and tracking of the row above. Money in is booked as a bank receipt and money out as a bank spend,
        with the tax taken out of the line amount.
      </p>
      <Notices notice={notice} />

      <datalist id="batch-accounts">
        {accounts.map((account) => (
          <option key={account.account_id} value={account.code}>
            {account.name}
          </option>
        ))}
      </datalist>
      <datalist id="batch-taxes">
        {taxCodes.map((code) => (
          <option key={code.tax_code_id} value={code.name} />
        ))}
      </datalist>
      <datalist id="batch-contacts">
        {contacts.map((contact) => (
          <option key={contact.contact_id} value={contact.name} />
        ))}
      </datalist>

      <section className="pane" aria-labelledby="batch-rows-title">
        <h2 id="batch-rows-title" className="visually-hidden">
          Lines to code
        </h2>
      {rows.length === 0 ? (
        <p className="pane-empty">{bankId === "" ? "Choose a bank account." : "No unmatched line is left for this account."}</p>
      ) : (
          <table className="grid" aria-labelledby="batch-rows-title">
            <thead>
              <tr>
                <th scope="col">Date</th>
                <th scope="col">Description</th>
                <th scope="col" className="amount">
                  Amount
                </th>
                <th scope="col">Account</th>
                <th scope="col">Tax code</th>
                <th scope="col">Contact</th>
                <th scope="col">Tracking</th>
                <th scope="col">Narrative</th>
                <th scope="col">Result</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((row, index) => {
                const done = row.state.kind === "posted";
                return (
                  <tr key={row.line.line_id} onKeyDown={(event) => onRowKeyDown(event, index)}>
                    <td>{row.line.date}</td>
                    <td className="narrative">{row.line.description}</td>
                    <td className="amount">{row.line.amount}</td>
                    <td>
                      <input
                        id={cellId(index, "account")}
                        aria-label={`Account for line ${index + 1}`}
                        list="batch-accounts"
                        value={row.cells.account}
                        onChange={(event) => setCell(index, "account", event.target.value)}
                        disabled={done}
                        autoComplete="off"
                      />
                    </td>
                    <td>
                      <input
                        id={cellId(index, "tax")}
                        aria-label={`Tax code for line ${index + 1}`}
                        list="batch-taxes"
                        value={row.cells.tax}
                        onChange={(event) => setCell(index, "tax", event.target.value)}
                        disabled={done}
                        autoComplete="off"
                      />
                    </td>
                    <td>
                      <input
                        id={cellId(index, "contact")}
                        aria-label={`Contact for line ${index + 1}`}
                        list="batch-contacts"
                        value={row.cells.contact}
                        onChange={(event) => setCell(index, "contact", event.target.value)}
                        disabled={done}
                        autoComplete="off"
                      />
                    </td>
                    <td>
                      <input
                        id={cellId(index, "tracking")}
                        aria-label={`Tracking for line ${index + 1}`}
                        value={row.cells.tracking}
                        onChange={(event) => setCell(index, "tracking", event.target.value)}
                        disabled={done}
                        autoComplete="off"
                      />
                    </td>
                    <td>
                      <input
                        id={cellId(index, "narrative")}
                        aria-label={`Narrative for line ${index + 1}`}
                        value={row.cells.narrative}
                        onChange={(event) => setCell(index, "narrative", event.target.value)}
                        disabled={done}
                        autoComplete="off"
                      />
                    </td>
                    <td>{row.state.kind === "open" ? "" : row.state.text}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
      )}
      </section>
    </main>
  );
}
