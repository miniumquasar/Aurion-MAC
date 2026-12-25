import { useCallback, useEffect, useRef, useState } from "react";
import type { KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { ContactRecord } from "./generated/ContactRecord";
import type { OpenItemRecord } from "./generated/OpenItemRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Kind = "customer_receipt" | "supplier_payment";

type Made = { allocationId: string; label: string; settled: string; paying: string };

// The Receipt and payment screen. A receipt (or a supplier payment) is posted
// to a bank account; the grid below it then lists the open invoices (or bills)
// of the same contact, oldest first, and the person types how much of the
// receipt goes to each. Posting and allocating are two commands, sent in
// sequence: a refused allocation leaves the posted receipt unallocated, and the
// refusal is shown. A receipt that is still unallocated can be chosen later.
// Nothing on this screen adds amounts: the open amounts are the kernel's text.
export function ReceiptScreen({ active, titleId }: ScreenProps) {
  const [kind, setKind] = useState<Kind>("customer_receipt");
  const [contactId, setContactId] = useState("");
  const [date, setDate] = useState(today);
  const [bankId, setBankId] = useState("");
  const [amount, setAmount] = useState("");
  // The receipt currency; empty for the book's base currency.
  const [currency, setCurrency] = useState("");
  const [postKey, setPostKey] = useState(() => crypto.randomUUID());
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [items, setItems] = useState<OpenItemRecord[]>([]);
  const [source, setSource] = useState("");
  const [allocDate, setAllocDate] = useState(today);
  const [amounts, setAmounts] = useState<Record<string, string>>({});
  const [made, setMade] = useState<Made[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const [differenceId, setDifferenceId] = useState("");
  const inFlight = useRef(false);
  const allocationKeys = useRef<Record<string, string>>({});

  const side = kind === "customer_receipt" ? "receivable" : "payable";
  const invoiceType = kind === "customer_receipt" ? "sales_invoice" : "purchase_bill";
  const bankAccounts = accounts.filter((account) => account.flags.includes("control_bank") && account.active);
  const counterFlag = kind === "customer_receipt" ? "control_ar" : "control_ap";
  const counter = accounts.find((account) => account.flags.includes(counterFlag) && account.active);

  const reload = useCallback(
    async (forSide: "receivable" | "payable") => {
      const accountReply = await send({ command: "list_accounts", args: {} }, "account_list");
      if (accountReply.ok) {
        setAccounts(accountReply.value);
      }
      const contactReply = await send({ command: "list_contacts", args: {} }, "contact_list");
      if (contactReply.ok) {
        setContacts(contactReply.value.filter((contact) => contact.state === "active"));
      }
      const reply = await send({ command: "list_open_items", args: { side: forSide } }, "open_item_list");
      if (reply.ok) {
        setItems(reply.value);
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    },
    [],
  );

  useEffect(() => {
    if (active) {
      void reload(side);
    }
  }, [active, side, reload]);

  const guarded = async (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      await work();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const nameOf = (item: OpenItemRecord) => `${item.journal_code}-${item.number}`;

  const post = () =>
    guarded(async () => {
      if (counter === undefined) {
        setNotice({ kind: "refused", code: "ShapeInvalid", detail: "The chart has no active receivables or payables control account." });
        return;
      }
      const saved = await send(
        {
          command: "save_document_draft",
          args: {
            document_type: kind,
            contact_id: contactId === "" ? undefined : contactId,
            bank_account: bankId === "" ? undefined : bankId,
            date,
            price_mode: "exclusive",
            narrative: "",
            currency: currency === "" ? undefined : currency,
            lines: [{ account_id: counter.account_id, description: "", amount, tracking: [] }],
          },
        },
        "draft_receipt",
      );
      if (!saved.ok) {
        setNotice({ kind: "refused", code: saved.code, detail: saved.detail });
        return;
      }
      const posted = await send(
        { command: "post_document", args: { draft_id: saved.value.draft_id, idempotency_key: postKey } },
        "commit_receipt",
      );
      if (!posted.ok) {
        setNotice({ kind: "refused", code: posted.code, detail: posted.detail });
        return;
      }
      setNotice({
        kind: "done",
        text: `Posted ${posted.value.journal_code}-${posted.value.number}. Allocate it below, or leave it unallocated.`,
      });
      setPostKey(crypto.randomUUID());
      setSource(posted.value.document_id);
      setAllocDate(date);
      setAmounts({});
      setMade([]);
      setAmount("");
      await reload(side);
      document.getElementById("receipt-grid-first")?.focus();
    });

  const allocate = () =>
    guarded(async () => {
      if (source === "") {
        setNotice({ kind: "refused", code: "NotFound", detail: "Post or choose a receipt first." });
        return;
      }
      const rows = invoices.filter((item) => (amounts[item.document_id] ?? "") !== "");
      for (const item of rows) {
        const keyOfRow = (allocationKeys.current[`${source}:${item.document_id}`] ??= crypto.randomUUID());
        const reply = await send(
          {
            command: "allocate",
            args: { from: source, to: item.document_id, amount: amounts[item.document_id], date: allocDate, idempotency_key: keyOfRow, currency: item.currency },
          },
          "allocation_receipt",
        );
        if (!reply.ok) {
          setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
          await reload(side);
          return;
        }
        setMade((current) => [...current, { allocationId: reply.value.allocation_id, label: `${nameOf(item)} for ${amounts[item.document_id]}`, settled: item.document_id, paying: source }]);
        setAmounts((current) => ({ ...current, [item.document_id]: "" }));
        delete allocationKeys.current[`${source}:${item.document_id}`];
        setNotice({ kind: "done", text: `Allocation ${reply.value.allocation_id} made to ${nameOf(item)}.` });
      }
      await reload(side);
    });

  const unallocate = (entry: Made) =>
    guarded(async () => {
      const reply = await send(
        { command: "unallocate", args: { allocation_id: entry.allocationId, idempotency_key: crypto.randomUUID() } },
        "allocation_receipt",
      );
      if (reply.ok) {
        setMade((current) => current.filter((row) => row.allocationId !== entry.allocationId));
        setNotice({ kind: "done", text: `Allocation ${entry.allocationId} is cancelled by allocation ${reply.value.allocation_id}.` });
        await reload(side);
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    });

  // The realised exchange difference of a foreign-currency settlement, posted by the person.
  const realise = (entry: Made) =>
    guarded(async () => {
      if (differenceId === "") {
        setNotice({ kind: "refused", code: "NotFound", detail: "Choose the exchange difference account first." });
        return;
      }
      const reply = await send(
        {
          command: "post_fx_realisation",
          args: { settled: entry.settled, paying: entry.paying, difference_account: differenceId, idempotency_key: crypto.randomUUID() },
        },
        "commit_receipt",
      );
      if (reply.ok) {
        setNotice({ kind: "done", text: `Posted exchange difference ${reply.value.journal_code}-${reply.value.number}.` });
        await reload(side);
      } else if (reply.code === "NoRate") {
        setNotice({ kind: "refused", code: reply.code, detail: "Both documents are in the base currency: there is no exchange difference." });
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    });

  const onScreenKeyDown = (event: KeyboardEvent) => {
    if (!(event.ctrlKey || event.metaKey)) {
      return;
    }
    const key = event.key.toLowerCase();
    if (key !== "enter" && key !== "l") {
      return;
    }
    event.preventDefault();
    if (event.repeat) {
      return;
    }
    if (key === "enter") {
      void post();
    } else {
      void allocate();
    }
  };

  // Oldest first: the kernel lists a side in journal and number order, and the
  // grid is sorted by accounting date.
  const invoices = items
    .filter((item) => item.document_type === invoiceType && item.contact_id === contactIdOfSource())
    .sort((a, b) => a.date.localeCompare(b.date) || a.number - b.number);
  // A credit note is an allocation source beside a receipt or payment (S10).
  const creditType = kind === "customer_receipt" ? "sales_credit_note" : "purchase_credit_note";
  const sources = items.filter(
    (item) => (item.document_type === kind || item.document_type === creditType) && item.contact_id === contactId,
  );
  const current = items.find((item) => item.document_id === source);

  function contactIdOfSource(): string {
    return items.find((item) => item.document_id === source)?.contact_id ?? contactId;
  }

  return (
    <main className="screen screen-wide" hidden={!active} onKeyDown={onScreenKeyDown}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Receipt and payment
        </h1>
        <label className="page-head-field">
          <span className="visually-hidden">Kind</span>
          <select
            value={kind}
            onChange={(event) => {
              setKind(event.target.value as Kind);
              setContactId("");
              setSource("");
            }}
          >
            <option value="customer_receipt">Customer receipt</option>
            <option value="supplier_payment">Supplier payment</option>
          </select>
        </label>
        <span className={current === undefined ? "status status-pending" : "status status-pass"}>
          {current === undefined ? "Nothing chosen" : `${nameOf(current)} open`}
        </span>
      </header>
      <p className="summary">
        Ctrl+Enter posts the receipt or payment to the bank account; Ctrl+L allocates the amounts typed in the
        grid. A receipt can stay unallocated and be allocated later.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
      <section className="pane" aria-labelledby="receipt-form-title">
        <div className="pane-body">
        <h2 id="receipt-form-title">New receipt or payment</h2>
        <div className="fields">
          <label>
            {kind === "customer_receipt" ? "Customer" : "Supplier"}
            <select value={contactId} onChange={(event) => setContactId(event.target.value)} required>
              <option value="">Choose a contact</option>
              {contacts.map((contact) => (
                <option key={contact.contact_id} value={contact.contact_id}>
                  {contact.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Date
            <input value={date} onChange={(event) => setDate(event.target.value)} placeholder="YYYY-MM-DD" autoComplete="off" required />
          </label>
          <label>
            Bank account
            <select value={bankId} onChange={(event) => setBankId(event.target.value)} required>
              <option value="">Choose a bank account</option>
              {bankAccounts.map((account) => (
                <option key={account.account_id} value={account.account_id}>
                  {account.code} {account.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Currency
            <input value={currency} onChange={(event) => setCurrency(event.target.value)} placeholder="Base currency" maxLength={3} autoComplete="off" />
          </label>
          <label>
            Amount
            <input className="amount" value={amount} onChange={(event) => setAmount(event.target.value)} inputMode="decimal" autoComplete="off" required />
          </label>
        </div>
        <div className="actions">
          <button type="button" className="primary" onClick={() => void post()} disabled={busy}>
            Post <kbd>Ctrl+Enter</kbd>
          </button>
        </div>
        </div>
      </section>

      <aside className="pane pane-detail" aria-labelledby="grid-title">
        <div className="pane-body">
        <h2 id="grid-title">Allocate</h2>
        <div className="fields">
          <label>
            Allocate from
            <select id="receipt-grid-first" value={source} onChange={(event) => setSource(event.target.value)}>
              <option value="">Choose a receipt or payment</option>
              {sources.map((item) => (
                <option key={item.document_id} value={item.document_id}>
                  {nameOf(item)} ({item.open} {item.currency} open)
                </option>
              ))}
              {current !== undefined && !sources.some((item) => item.document_id === source) && (
                <option value={source}>
                  {nameOf(current)} ({current.open} open)
                </option>
              )}
            </select>
          </label>
          <label>
            Allocation date
            <input value={allocDate} onChange={(event) => setAllocDate(event.target.value)} placeholder="YYYY-MM-DD" autoComplete="off" />
          </label>
        </div>
        {source === "" ? (
          <p className="pane-empty">Post a receipt or payment, or choose one that is still open.</p>
        ) : invoices.length === 0 ? (
          <p className="pane-empty">Nothing is open for this contact.</p>
        ) : (
          <table className="grid" aria-label="Open documents to allocate to, oldest first">
            <thead>
              <tr>
                <th scope="col">Document</th>
                <th scope="col">Date</th>
                <th scope="col">Due</th>
                <th scope="col" className="amount">
                  Open
                </th>
                <th scope="col">Allocate</th>
              </tr>
            </thead>
            <tbody>
              {invoices.map((item) => (
                <tr key={item.document_id}>
                  <th scope="row">{nameOf(item)}</th>
                  <td>{item.date}</td>
                  <td>{item.due_date ?? ""}</td>
                  <td className="amount">{item.open} {item.currency}</td>
                  <td>
                    <input
                      className="amount"
                      aria-label={`Amount to allocate to ${nameOf(item)}`}
                      value={amounts[item.document_id] ?? ""}
                      onChange={(event) => setAmounts({ ...amounts, [item.document_id]: event.target.value })}
                      inputMode="decimal"
                      autoComplete="off"
                    />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        <div className="actions">
          <button type="button" className="primary" onClick={() => void allocate()} disabled={busy || source === ""}>
            Allocate <kbd>Ctrl+L</kbd>
          </button>
        </div>
        {current !== undefined && (
          <p className="summary">
            {nameOf(current)} is still open for {current.open}.
          </p>
        )}
        </div>
        {made.length > 0 && (
          <div className="pane-foot">
            <h2>
              Allocations made <span className="count">{made.length}</span>
            </h2>
            <label>
              Exchange difference account
              <select id="receipt-fx-account" value={differenceId} onChange={(event) => setDifferenceId(event.target.value)}>
                <option value="">Choose an account</option>
                {accounts
                  .filter((account) => account.active)
                  .map((account) => (
                    <option key={account.account_id} value={account.account_id}>
                      {account.code} {account.name}
                    </option>
                  ))}
              </select>
            </label>
            <ul aria-label="Allocations made">
              {made.map((entry) => (
                <li key={entry.allocationId}>
                  Allocation {entry.allocationId}: {entry.label}{" "}
                  <button type="button" disabled={busy} onClick={() => void unallocate(entry)}>
                    Un-allocate {entry.allocationId}
                  </button>{" "}
                  <button type="button" disabled={busy} onClick={() => void realise(entry)}>
                    Post exchange difference
                  </button>
                </li>
              ))}
            </ul>
          </div>
        )}
      </aside>
      </div>
    </main>
  );
}
