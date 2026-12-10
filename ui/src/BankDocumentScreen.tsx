import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { CommitReceiptRecord } from "./generated/CommitReceiptRecord";
import type { ContactRecord } from "./generated/ContactRecord";
import type { PreviewRecord } from "./generated/PreviewRecord";
import type { PriceMode } from "./generated/PriceMode";
import type { TaxCodeRecord } from "./generated/TaxCodeRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Kind = "bank_spend" | "bank_receive";

type LineForm = { key: string; accountId: string; description: string; amount: string; taxCodeId: string };

type Entry = {
  kind: Kind;
  bankId: string;
  contactId: string;
  date: string;
  priceMode: PriceMode;
  narrative: string;
  lines: LineForm[];
  // The key of this entry form: made once, reused when the same form is
  // posted again, replaced when the next document starts.
  idempotencyKey: string;
};

function emptyLine(): LineForm {
  return { key: crypto.randomUUID(), accountId: "", description: "", amount: "", taxCodeId: "" };
}

function emptyEntry(kind: Kind = "bank_spend"): Entry {
  return {
    kind,
    bankId: "",
    contactId: "",
    date: today(),
    priceMode: "exclusive",
    narrative: "",
    lines: [emptyLine()],
    idempotencyKey: crypto.randomUUID(),
  };
}

function receiptName(receipt: CommitReceiptRecord): string {
  return `${receipt.journal_code}-${receipt.number}`;
}

// The Bank spend and receive screen: one form for money that left or entered a
// bank account with tax on it. Save and preview saves the draft and asks the
// kernel for its tax and totals; Post is offered only for the draft whose
// preview is on screen, and any edit withdraws the preview. The screen holds no
// arithmetic: every figure it shows was written by the kernel.
export function BankDocumentScreen({ active, titleId }: ScreenProps) {
  const [entry, setEntry] = useState<Entry>(emptyEntry);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [codes, setCodes] = useState<TaxCodeRecord[]>([]);
  const [draftId, setDraftId] = useState<string | undefined>(undefined);
  const [preview, setPreview] = useState<PreviewRecord | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const accountReply = await send({ command: "list_accounts", args: {} }, "account_list");
    if (accountReply.ok) {
      setAccounts(accountReply.value.filter((account) => account.active));
    }
    const contactReply = await send({ command: "list_contacts", args: {} }, "contact_list");
    if (contactReply.ok) {
      setContacts(contactReply.value.filter((contact) => contact.state === "active"));
    }
    const codeReply = await send({ command: "list_tax_codes", args: {} }, "tax_code_list");
    if (codeReply.ok) {
      setCodes(codeReply.value.filter((code) => code.state === "active"));
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const bankAccounts = accounts.filter((account) => account.flags.includes("control_bank"));
  const lineType = entry.kind === "bank_spend" ? "expense" : "income";
  const lineAccounts = accounts.filter((account) => account.type === lineType);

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

  const changeKind = (kind: Kind) => {
    // The line accounts of the other kind do not apply.
    edit({ kind, lines: entry.lines.map((line) => ({ ...line, accountId: "" })) });
  };

  const addLine = () => {
    const line = emptyLine();
    edit({ lines: [...entry.lines, line] });
    setTimeout(() => document.getElementById(`bank-account-${line.key}`)?.focus(), 0);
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
            bank_account: entry.bankId === "" ? undefined : entry.bankId,
            price_mode: entry.priceMode,
            narrative: entry.narrative,
            lines: entry.lines.map((line) => ({
              account_id: line.accountId,
              description: line.description,
              amount: line.amount,
              tax_code_id: line.taxCodeId === "" ? undefined : line.taxCodeId,
              tracking: [],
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
      const reply = await send(
        { command: "post_document", args: { draft_id: draftId, idempotency_key: entry.idempotencyKey } },
        "commit_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      const replayed = reply.value.replayed ? " This was a repeat of an earlier post; nothing new was written." : "";
      setNotice({ kind: "done", text: `Posted ${receiptName(reply.value)}.${replayed}` });
      // The next document is a new form with a new key; the kind and the bank account stay.
      setEntry({ ...emptyEntry(entry.kind), bankId: entry.bankId });
      setDraftId(undefined);
      setPreview(undefined);
      document.getElementById("bank-kind")?.focus();
    });

  const startNew = () => {
    setEntry(emptyEntry());
    setDraftId(undefined);
    setPreview(undefined);
    document.getElementById("bank-kind")?.focus();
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

  return (
    <main className="screen screen-wide" hidden={!active} onKeyDown={onScreenKeyDown}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Bank spend and receive
        </h1>
        <label className="page-head-field">
          <span className="visually-hidden">Kind</span>
          <select id="bank-kind" value={entry.kind} onChange={(event) => changeKind(event.target.value as Kind)}>
            <option value="bank_spend">Bank spend (money out)</option>
            <option value="bank_receive">Bank receipt (money in)</option>
          </select>
        </label>
        <span className={preview === undefined ? "status status-pending" : "status status-pass"}>
          {preview !== undefined ? "Previewed, not posted" : draftId === undefined ? "Not saved" : "Draft, no preview"}
        </span>
      </header>
      <p className="summary">
        Money that left a bank account (a spend) or came into it (a receipt), with tax. Ctrl+S saves the draft and shows its
        tax and totals; Ctrl+Enter posts the draft that is shown; Ctrl+N starts a new one. Any change withdraws the preview.
      </p>
      <Notices notice={notice} />

      <dl className="stats" aria-label="Totals of the previewed draft">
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
      </dl>

      <div className="workbench">
      <form className="pane" onSubmit={onSubmit} aria-labelledby="bank-form-title">
        <div className="pane-body">
        <h2 id="bank-form-title">{draftId === undefined ? "New bank document" : `Bank draft ${draftId}`}</h2>
        <div className="fields">
          <label>
            Bank account
            <select id="bank-account" value={entry.bankId} onChange={(event) => edit({ bankId: event.target.value })} required>
              <option value="">Choose a bank account</option>
              {bankAccounts.map((account) => (
                <option key={account.account_id} value={account.account_id}>
                  {account.code} {account.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Contact (optional)
            <select value={entry.contactId} onChange={(event) => edit({ contactId: event.target.value })}>
              <option value="">No contact</option>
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
            Amounts are
            <select value={entry.priceMode} onChange={(event) => edit({ priceMode: event.target.value as PriceMode })}>
              <option value="exclusive">Tax exclusive (net)</option>
              <option value="inclusive">Tax inclusive (gross)</option>
            </select>
          </label>
          <label className="wide">
            Narrative
            <input value={entry.narrative} onChange={(event) => edit({ narrative: event.target.value })} autoComplete="off" />
          </label>
        </div>
        </div>

        <table className="grid" aria-label="Lines">
          <thead>
            <tr>
              <th scope="col">Account</th>
              <th scope="col">Description</th>
              <th scope="col">Amount</th>
              <th scope="col">Tax code</th>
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
                    id={`bank-account-${line.key}`}
                    aria-label={`Line ${index + 1} account`}
                    value={line.accountId}
                    onChange={(event) => editLine(line.key, { accountId: event.target.value })}
                    required
                  >
                    <option value="">Choose an account</option>
                    {lineAccounts.map((account) => (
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
                  <button type="button" onClick={() => removeLine(line.key)} aria-label={`Remove line ${index + 1}`}>
                    Remove
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
        <div className="pane-foot">
        <div className="actions">
          <button type="button" onClick={addLine}>
            Add line
          </button>
          <button type="submit" className="primary" disabled={busy}>
            Save and preview <kbd>Ctrl+S</kbd>
          </button>
          <button type="button" className="primary" onClick={() => void post()} disabled={busy || preview === undefined}>
            Post <kbd>Ctrl+Enter</kbd>
          </button>
          <button type="button" onClick={startNew}>
            New <kbd>Ctrl+N</kbd>
          </button>
        </div>
        </div>
      </form>

      <aside className="pane pane-detail" aria-labelledby="bank-preview-title">
        <div className="pane-body">
          <h2 id="bank-preview-title">Preview of the tax</h2>
          {preview === undefined && <p className="pane-empty">Save and preview to see the tax and totals of each line.</p>}
        </div>
        {preview !== undefined && (
          <table aria-labelledby="bank-preview-title">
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
              </tr>
            </thead>
            <tbody>
              {preview.lines.map((line) => (
                <tr key={line.line_index}>
                  <th scope="row">{line.line_index + 1}</th>
                  <td className="amount">{line.net}</td>
                  <td className="amount">{line.tax}</td>
                  <td className="amount">{line.gross}</td>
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
        )}
      </aside>
      </div>
    </main>
  );
}
