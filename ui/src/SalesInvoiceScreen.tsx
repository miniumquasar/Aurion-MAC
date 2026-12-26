import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { CommitReceiptRecord } from "./generated/CommitReceiptRecord";
import type { ContactRecord } from "./generated/ContactRecord";
import type { DocumentTaxView } from "./generated/DocumentTaxView";
import type { OpenItemRecord } from "./generated/OpenItemRecord";
import type { PreviewRecord } from "./generated/PreviewRecord";
import type { PriceMode } from "./generated/PriceMode";
import type { TaxCodeRecord } from "./generated/TaxCodeRecord";
import type { TrackingCategoryRecord } from "./generated/TrackingCategoryRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type LineForm = {
  key: string;
  accountId: string;
  description: string;
  amount: string;
  taxCodeId: string;
  // A person's override of the tax reference date, with the reason (S10).
  overrideDate: string;
  overrideReason: string;
  // For a credit note: the posted invoice and the line it reduces (S10).
  originalDocumentId: string;
  originalLineIndex: string;
  // Optional; it changes no amount, tax or posting.
  quantity: string;
  // One tracking value, or "" for none.
  trackingId: string;
};

type Entry = {
  kind: "sales_invoice" | "sales_credit_note";
  contactId: string;
  date: string;
  documentDate: string;
  supplyDate: string;
  dueDate: string;
  priceMode: PriceMode;
  narrative: string;
  // The document currency; empty for the book's base currency.
  currency: string;
  lines: LineForm[];
  // The key of this entry form: made once, reused when the same form is
  // posted again, replaced when the next invoice starts.
  idempotencyKey: string;
};

function emptyLine(): LineForm {
  return {
    key: crypto.randomUUID(),
    accountId: "",
    description: "",
    amount: "",
    taxCodeId: "",
    overrideDate: "",
    overrideReason: "",
    originalDocumentId: "",
    originalLineIndex: "",
    quantity: "",
    trackingId: "",
  };
}

function emptyEntry(): Entry {
  return {
    kind: "sales_invoice",
    contactId: "",
    date: today(),
    documentDate: "",
    supplyDate: "",
    dueDate: "",
    priceMode: "exclusive",
    narrative: "",
    currency: "",
    lines: [emptyLine()],
    idempotencyKey: crypto.randomUUID(),
  };
}

function receiptName(receipt: CommitReceiptRecord): string {
  return `${receipt.journal_code}-${receipt.number}`;
}

// The Sales invoice screen: one form for a tax-exclusive or tax-inclusive
// invoice. Save and preview saves the draft and asks the kernel for its tax
// and totals; Post is offered only for the draft whose preview is on screen,
// and any edit withdraws the preview. The screen holds no arithmetic: every
// figure it shows was written by the kernel. Below the form, the open
// receivables, each of which can be reversed.
export function SalesInvoiceScreen({ active, titleId }: ScreenProps) {
  const [entry, setEntry] = useState<Entry>(emptyEntry);
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [codes, setCodes] = useState<TaxCodeRecord[]>([]);
  const [incomeAccounts, setIncomeAccounts] = useState<AccountRecord[]>([]);
  const [items, setItems] = useState<OpenItemRecord[]>([]);
  const [tracking, setTracking] = useState<TrackingCategoryRecord[]>([]);
  const [draftId, setDraftId] = useState<string | undefined>(undefined);
  const [preview, setPreview] = useState<PreviewRecord | undefined>(undefined);
  // What the last posted document stored about its tax (S10).
  const [proof, setProof] = useState<DocumentTaxView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const contactReply = await send({ command: "list_contacts", args: {} }, "contact_list");
    if (contactReply.ok) {
      setContacts(contactReply.value.filter((contact) => contact.state === "active"));
    }
    const codeReply = await send({ command: "list_tax_codes", args: {} }, "tax_code_list");
    if (codeReply.ok) {
      setCodes(codeReply.value.filter((code) => code.state === "active"));
    }
    const accountReply = await send({ command: "list_accounts", args: {} }, "account_list");
    if (accountReply.ok) {
      setIncomeAccounts(accountReply.value.filter((account) => account.type === "income" && account.active));
    }
    const trackingReply = await send({ command: "list_tracking", args: {} }, "tracking_list");
    if (trackingReply.ok) {
      setTracking(trackingReply.value.filter((category) => category.active));
    }
    const itemReply = await send({ command: "list_open_items", args: { side: "receivable" } }, "open_item_list");
    if (itemReply.ok) {
      setItems(itemReply.value);
    } else {
      setNotice({ kind: "refused", code: itemReply.code });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  // Any edit withdraws the preview: the figures on screen belong to the draft
  // as it was saved.
  const edit = (changes: Partial<Entry>) => {
    setEntry((current) => ({ ...current, ...changes }));
    setPreview(undefined);
  };

  const editLine = (key: string, changes: Partial<LineForm>) => {
    setEntry((current) => ({
      ...current,
      lines: current.lines.map((line) => (line.key === key ? { ...line, ...changes } : line)),
    }));
    setPreview(undefined);
  };

  const addLine = () => {
    const line = emptyLine();
    edit({ lines: [...entry.lines, line] });
    setTimeout(() => document.getElementById(`invoice-account-${line.key}`)?.focus(), 0);
  };

  const removeLine = (key: string) => {
    const left = entry.lines.filter((line) => line.key !== key);
    edit({ lines: left.length === 0 ? [emptyLine()] : left });
  };

  // One call at a time: the ref, not the state, is the guard.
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

  const savePreview = () =>
    guarded(async () => {
      const saved = await send(
        {
          command: "save_document_draft",
          args: {
            draft_id: draftId,
            document_type: entry.kind,
            contact_id: entry.contactId === "" ? undefined : entry.contactId,
            date: entry.date,
            document_date: entry.documentDate === "" ? undefined : entry.documentDate,
            supply_date: entry.supplyDate === "" ? undefined : entry.supplyDate,
            due_date: entry.dueDate === "" ? undefined : entry.dueDate,
            price_mode: entry.priceMode,
            narrative: entry.narrative,
            currency: entry.currency === "" ? undefined : entry.currency,
            lines: entry.lines.map((line) => ({
              account_id: line.accountId,
              description: line.description,
              amount: line.amount,
              tax_code_id: line.taxCodeId === "" ? undefined : line.taxCodeId,
              reference_date_override: line.overrideDate === "" ? undefined : line.overrideDate,
              reference_date_reason: line.overrideDate === "" ? undefined : line.overrideReason,
              original_document_id: line.originalDocumentId === "" ? undefined : line.originalDocumentId,
              original_line_index: line.originalDocumentId === "" || line.originalLineIndex === "" ? undefined : line.originalLineIndex,
              tracking: line.trackingId === "" ? [] : [line.trackingId],
              quantity: line.quantity === "" ? undefined : line.quantity,
            })),
          },
        },
        "draft_receipt",
      );
      if (!saved.ok) {
        setPreview(undefined);
        setNotice({ kind: "refused", code: saved.code, detail: saved.detail });
        return;
      }
      setDraftId(saved.value.draft_id);
      const shown = await send({ command: "preview_document", args: { draft_id: saved.value.draft_id } }, "document_preview");
      if (!shown.ok) {
        setPreview(undefined);
        setNotice({ kind: "refused", code: shown.code, detail: shown.detail });
        return;
      }
      setPreview(shown.value);
      setNotice({
        kind: "done",
        text: `Preview of draft ${saved.value.draft_id}: net ${shown.value.net_total}, tax ${shown.value.tax_total}, gross ${shown.value.gross_total}. Nothing is posted yet.`,
      });
    });

  const post = () =>
    guarded(async () => {
      if (draftId === undefined || preview === undefined) {
        setNotice({ kind: "refused", code: "PreviewFirst" });
        return;
      }
      const sentKey = entry.idempotencyKey;
      const reply = await send(
        { command: "post_document", args: { draft_id: draftId, idempotency_key: sentKey } },
        "commit_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      const replayed = reply.value.replayed ? " This was a repeat of an earlier post; nothing new was written." : "";
      setNotice({ kind: "done", text: `Posted ${receiptName(reply.value)}.${replayed}` });
      const shownProof = await send({ command: "document_tax", args: { document_id: reply.value.document_id } }, "document_tax");
      setProof(shownProof.ok ? shownProof.value : undefined);
      // The next invoice is a new form with a new key.
      setEntry(emptyEntry());
      setDraftId(undefined);
      setPreview(undefined);
      await reload();
      document.getElementById("invoice-contact")?.focus();
    });

  const reverse = (item: OpenItemRecord) =>
    guarded(async () => {
      const reply = await send(
        {
          command: "reverse_document",
          args: { document_id: item.document_id, idempotency_key: crypto.randomUUID() },
        },
        "commit_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({
        kind: "done",
        text: `Reversed ${item.journal_code}-${item.number} with ${receiptName(reply.value)}.`,
      });
      await reload();
    });

  const startNew = () => {
    setEntry(emptyEntry());
    setDraftId(undefined);
    setPreview(undefined);
    document.getElementById("invoice-contact")?.focus();
  };

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void savePreview();
  };

  const onScreenKeyDown = (event: KeyboardEvent) => {
    if (!(event.ctrlKey || event.metaKey)) {
      return;
    }
    const key = event.key.toLowerCase();
    if (key !== "s" && key !== "n" && key !== "enter") {
      return;
    }
    event.preventDefault();
    if (event.repeat) {
      return;
    }
    if (key === "s") {
      void savePreview();
    } else if (key === "enter") {
      void post();
    } else {
      startNew();
    }
  };

  const contactName = (id: string) => contacts.find((contact) => contact.contact_id === id)?.name ?? id;

  return (
    <main className="screen screen-wide" hidden={!active} onKeyDown={onScreenKeyDown}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Sales invoice and credit note
        </h1>
        <label className="page-head-field">
          <span className="visually-hidden">Document</span>
          <select id="invoice-kind" value={entry.kind} onChange={(event) => edit({ kind: event.target.value as Entry["kind"] })}>
            <option value="sales_invoice">Sales invoice</option>
            <option value="sales_credit_note">Sales credit note</option>
          </select>
        </label>
        <span className={preview === undefined ? "status status-pending" : "status status-pass"}>
          {preview !== undefined ? "Previewed" : draftId === undefined ? "Not saved" : "Draft"}
        </span>
      </header>
      <p className="summary">
        Ctrl+S saves the draft and shows its tax and totals; Ctrl+Enter posts the draft that is shown. Ctrl+N
        starts a new invoice. In an exclusive invoice the amounts are net of tax; in an inclusive one they
        include it. Any change withdraws the preview. Quantity is optional and changes no amount, tax or posting.
      </p>
      <Notices notice={notice} />

      <dl className="stats" aria-label="Totals of the preview">
        <div className="stat">
          <dt>Net</dt>
          <dd>{preview?.net_total ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Tax</dt>
          <dd>{preview?.tax_total ?? "–"}</dd>
        </div>
        <div className="stat stat-key">
          <dt>Gross</dt>
          <dd>{preview?.gross_total ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Lines</dt>
          <dd className="stat-words">{entry.lines.length} entered</dd>
        </div>
      </dl>

      <div className="workbench">
      <form className="pane" onSubmit={onSubmit} aria-labelledby="invoice-form-title">
        <div className="pane-body">
        <h2 id="invoice-form-title">{draftId === undefined ? "New invoice" : `Invoice draft ${draftId}`}</h2>
        <div className="fields">
          <label>
            Customer
            <select id="invoice-contact" value={entry.contactId} onChange={(event) => edit({ contactId: event.target.value })} required>
              <option value="">Choose a customer</option>
              {contacts.map((contact) => (
                <option key={contact.contact_id} value={contact.contact_id}>
                  {contact.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Date
            <input value={entry.date} onChange={(event) => edit({ date: event.target.value })} placeholder="YYYY-MM-DD" autoComplete="off" required />
          </label>
          <label>
            Document date
            <input value={entry.documentDate} onChange={(event) => edit({ documentDate: event.target.value })} placeholder="YYYY-MM-DD" autoComplete="off" />
          </label>
          <label>
            Supply date
            <input value={entry.supplyDate} onChange={(event) => edit({ supplyDate: event.target.value })} placeholder="YYYY-MM-DD" autoComplete="off" />
          </label>
          <label>
            Due date
            <input value={entry.dueDate} onChange={(event) => edit({ dueDate: event.target.value })} placeholder="YYYY-MM-DD" autoComplete="off" />
          </label>
          <label>
            Amounts are
            <select value={entry.priceMode} onChange={(event) => edit({ priceMode: event.target.value as PriceMode })}>
              <option value="exclusive">Tax exclusive (net)</option>
              <option value="inclusive">Tax inclusive (gross)</option>
            </select>
          </label>
          <label>
            Currency
            <input value={entry.currency} onChange={(event) => edit({ currency: event.target.value })} placeholder="Base currency" maxLength={3} autoComplete="off" />
          </label>
          <label className="wide">
            Narrative
            <input value={entry.narrative} onChange={(event) => edit({ narrative: event.target.value })} autoComplete="off" />
          </label>
        </div>

        <table className="grid" aria-label="Invoice lines">
          <thead>
            <tr>
              <th scope="col">Account</th>
              <th scope="col">Description</th>
              <th scope="col">Quantity</th>
              <th scope="col">Amount</th>
              <th scope="col">Tax code</th>
              <th scope="col">Tracking</th>
              <th scope="col">Tax date override</th>
              <th scope="col">Reason</th>
              {entry.kind === "sales_credit_note" && <th scope="col">Original invoice and line</th>}
              <th scope="col">
                <span className="visually-hidden">Remove</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {entry.lines.map((line, index) => (
              <tr key={line.key}>
                <td>
                  <select
                    id={`invoice-account-${line.key}`}
                    aria-label={`Line ${index + 1} account`}
                    value={line.accountId}
                    onChange={(event) => editLine(line.key, { accountId: event.target.value })}
                    required
                  >
                    <option value="">Choose an account</option>
                    {incomeAccounts.map((account) => (
                      <option key={account.account_id} value={account.account_id}>
                        {account.code} {account.name}
                      </option>
                    ))}
                  </select>
                </td>
                <td>
                  <input
                    aria-label={`Line ${index + 1} description`}
                    value={line.description}
                    onChange={(event) => editLine(line.key, { description: event.target.value })}
                    autoComplete="off"
                  />
                </td>
                <td>
                  <input
                    className="amount"
                    aria-label={`Line ${index + 1} quantity`}
                    value={line.quantity}
                    onChange={(event) => editLine(line.key, { quantity: event.target.value })}
                    inputMode="decimal"
                    autoComplete="off"
                  />
                </td>
                <td>
                  <input
                    className="amount"
                    aria-label={`Line ${index + 1} amount`}
                    value={line.amount}
                    onChange={(event) => editLine(line.key, { amount: event.target.value })}
                    inputMode="decimal"
                    autoComplete="off"
                    required
                  />
                </td>
                <td>
                  <select
                    aria-label={`Line ${index + 1} tax code`}
                    value={line.taxCodeId}
                    onChange={(event) => editLine(line.key, { taxCodeId: event.target.value })}
                    required
                  >
                    <option value="">Choose a tax code</option>
                    {codes.map((code) => (
                      <option key={code.tax_code_id} value={code.tax_code_id}>
                        {code.name} ({code.rate})
                      </option>
                    ))}
                  </select>
                </td>
                <td>
                  <select
                    aria-label={`Line ${index + 1} tracking`}
                    value={line.trackingId}
                    onChange={(event) => editLine(line.key, { trackingId: event.target.value })}
                  >
                    <option value="">None</option>
                    {tracking.map((category) => (
                      <optgroup key={category.category_id} label={category.name}>
                        {category.values
                          .filter((value) => value.active)
                          .map((value) => (
                            <option key={value.value_id} value={value.value_id}>
                              {value.name}
                            </option>
                          ))}
                      </optgroup>
                    ))}
                  </select>
                </td>
                <td>
                  <input
                    aria-label={`Line ${index + 1} tax date override`}
                    value={line.overrideDate}
                    onChange={(event) => editLine(line.key, { overrideDate: event.target.value })}
                    placeholder="YYYY-MM-DD"
                    autoComplete="off"
                  />
                </td>
                <td>
                  <input
                    aria-label={`Line ${index + 1} override reason`}
                    value={line.overrideReason}
                    onChange={(event) => editLine(line.key, { overrideReason: event.target.value })}
                    autoComplete="off"
                  />
                </td>
                {entry.kind === "sales_credit_note" && (
                  <td>
                    <select
                      aria-label={`Line ${index + 1} original invoice`}
                      value={line.originalDocumentId}
                      onChange={(event) => editLine(line.key, { originalDocumentId: event.target.value })}
                    >
                      <option value="">No original (own date, flagged)</option>
                      {items
                        .filter((item) => item.document_type === "sales_invoice")
                        .map((item) => (
                          <option key={item.document_id} value={item.document_id}>
                            {item.journal_code}-{item.number}
                          </option>
                        ))}
                    </select>
                    <input
                      aria-label={`Line ${index + 1} original line`}
                      value={line.originalLineIndex}
                      onChange={(event) => editLine(line.key, { originalLineIndex: event.target.value })}
                      placeholder="line 0, 1, ..."
                      inputMode="numeric"
                      autoComplete="off"
                    />
                  </td>
                )}
                <td>
                  <button type="button" onClick={() => removeLine(line.key)} aria-label={`Remove line ${index + 1}`}>
                    Remove
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        <div className="actions">
          <button type="button" onClick={addLine}>
            Add line
          </button>
        </div>
        </div>

        <div className="pane-foot actions">
          <button type="submit" className="primary" disabled={busy}>
            Save and preview <kbd>Ctrl+S</kbd>
          </button>
          <button type="button" className="primary" onClick={() => void post()} disabled={busy || preview === undefined}>
            Post <kbd>Ctrl+Enter</kbd>
          </button>
          <button type="button" onClick={startNew}>
            New invoice <kbd>Ctrl+N</kbd>
          </button>
        </div>
      </form>

      <aside className="pane pane-detail" aria-label="The tax of this document">
      {preview === undefined ? (
        <div className="pane-body">
          <h2>Preview of the tax</h2>
          <p className="pane-empty">Save and preview to see the tax and totals the kernel works out.</p>
        </div>
      ) : (
        <section className="pane-body" aria-labelledby="preview-title">
          <h2 id="preview-title">Preview of the tax</h2>
          <table aria-labelledby="preview-title">
            <thead>
              <tr>
                <th scope="col">Line</th>
                <th scope="col" className="amount">
                  Net
                </th>
                <th scope="col" className="amount">
                  Tax
                </th>
                <th scope="col" className="amount">
                  Gross
                </th>
                <th scope="col">Tax date</th>
              </tr>
            </thead>
            <tbody>
              {preview.lines.map((line) => (
                <tr key={line.line_index}>
                  <th scope="row">{line.line_index + 1}</th>
                  <td className="amount">{line.net}</td>
                  <td className="amount">{line.tax}</td>
                  <td className="amount">{line.gross}</td>
                  <td>
                    {line.reference_date ?? ""}
                    {line.computed_date !== null ? ` (computed ${line.computed_date}, overridden)` : ""}
                  </td>
                </tr>
              ))}
            </tbody>
            <tfoot>
              <tr>
                <th scope="row">Total</th>
                <td className="amount">{preview.net_total}</td>
                <td className="amount">{preview.tax_total}</td>
                <td className="amount">{preview.gross_total}</td>
              </tr>
            </tfoot>
          </table>
        </section>
      )}

      {proof !== undefined && (
        <section className="pane-foot" aria-labelledby="proof-title">
          <h2 id="proof-title">What the posted document stored about its tax</h2>
          <p className="summary">
            Pin set {proof.pin_set_id ?? "none"}; module {proof.module_versions.join(", ") || "none"}.
          </p>
          <table aria-labelledby="proof-title">
            <thead>
              <tr>
                <th scope="col">Line</th>
                <th scope="col">Role</th>
                <th scope="col" className="amount">
                  Base
                </th>
                <th scope="col" className="amount">
                  Tax
                </th>
                <th scope="col">Rate</th>
                <th scope="col">Rule versions</th>
              </tr>
            </thead>
            <tbody>
              {proof.components.map((component) => (
                <tr key={component.component_id}>
                  <th scope="row">{component.line_index + 1}</th>
                  <td>{component.role}</td>
                  <td className="amount">{component.base}</td>
                  <td className="amount">{component.tax}</td>
                  <td>{component.rate}</td>
                  <td>{component.rule_version_ids.join(", ")}</td>
                </tr>
              ))}
            </tbody>
          </table>
          {proof.reference_dates.map((record) => (
            <p key={record.line_index} className="summary">
              Line {record.line_index + 1}: tax date {record.reference_date}
              {record.computed_date !== null ? ` (computed ${record.computed_date}; overridden: ${record.override_reason ?? ""})` : ""}
              {record.no_original ? " - credit note with no original line" : ""}
            </p>
          ))}
        </section>
      )}
      </aside>
      </div>

      <h2 id="open-receivables-title">
        Open receivables <span className="count">{items.length}</span>
      </h2>
      <section className="pane" aria-labelledby="open-receivables-title">
      {items.length === 0 ? (
        <p className="pane-empty">No open receivables.</p>
      ) : (
        <table aria-labelledby="open-receivables-title">
          <thead>
            <tr>
              <th scope="col">Invoice</th>
              <th scope="col">Customer</th>
              <th scope="col">Date</th>
              <th scope="col">Due</th>
              <th scope="col" className="amount">
                Original
              </th>
              <th scope="col" className="amount">
                Open
              </th>
              <th scope="col">
                <span className="visually-hidden">Reverse</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {items.map((item) => (
              <tr key={item.document_id}>
                <th scope="row">
                  {item.journal_code}-{item.number}
                </th>
                <td>{contactName(item.contact_id)}</td>
                <td>{item.date}</td>
                <td>{item.due_date ?? ""}</td>
                <td className="amount">{item.original}</td>
                <td className="amount">{item.open}</td>
                <td>
                  <button type="button" disabled={busy} onClick={() => void reverse(item)} aria-label={`Reverse ${item.journal_code}-${item.number}`}>
                    Reverse
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      </section>
    </main>
  );
}
