import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Entry = {
  fromId: string;
  toId: string;
  date: string;
  amount: string;
  narrative: string;
  // The key of this form: made once, reused when the same form is sent again,
  // replaced when the next transfer starts.
  idempotencyKey: string;
};

function emptyEntry(): Entry {
  return { fromId: "", toId: "", date: today(), amount: "", narrative: "", idempotencyKey: crypto.randomUUID() };
}

// The Bank transfer screen: money moved from one bank account to another. The
// transfer has one amount and no tax; it is numbered in the journal of the
// account it leaves. Posting saves the draft and posts it in one go; the kernel
// refuses a transfer to the same account.
export function BankTransferScreen({ active, titleId }: ScreenProps) {
  const [entry, setEntry] = useState<Entry>(emptyEntry);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_accounts", args: {} }, "account_list");
    if (reply.ok) {
      setAccounts(reply.value.filter((account) => account.active && account.flags.includes("control_bank")));
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const edit = (changes: Partial<Entry>) => setEntry((current) => ({ ...current, ...changes }));

  const post = async () => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const saved = await send(
        {
          command: "save_document_draft",
          args: {
            document_type: "bank_transfer",
            date: entry.date,
            bank_account: entry.fromId === "" ? undefined : entry.fromId,
            to_bank_account: entry.toId === "" ? undefined : entry.toId,
            price_mode: "exclusive",
            narrative: entry.narrative,
            lines: [{ account_id: entry.toId, description: entry.narrative, amount: entry.amount, tracking: [] }],
          },
        },
        "draft_receipt",
      );
      if (!saved.ok) {
        setNotice({ kind: "refused", code: saved.code, detail: saved.detail });
        return;
      }
      const reply = await send(
        { command: "post_document", args: { draft_id: saved.value.draft_id, idempotency_key: entry.idempotencyKey } },
        "commit_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({ kind: "done", text: `Posted ${reply.value.journal_code}-${reply.value.number}.` });
      setEntry(emptyEntry());
      document.getElementById("transfer-from")?.focus();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void post();
  };

  return (
    <main className="screen" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Bank transfer
        </h1>      </header>
      <p className="summary">
        Moves money from one bank account to another. It credits the account it leaves and debits the account it enters,
        and has no tax. Enter posts it.
      </p>
      <Notices notice={notice} />
      <form className="pane" onSubmit={onSubmit} aria-labelledby="transfer-title">
        <div className="pane-body">
          <h2 id="transfer-title">New transfer</h2>
          <div className="fields">
          <label>
            From
            <select id="transfer-from" value={entry.fromId} onChange={(event) => edit({ fromId: event.target.value })} required>
              <option value="">Choose the account it leaves</option>
              {accounts.map((account) => (
                <option key={account.account_id} value={account.account_id}>
                  {account.code} {account.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            To
            <select value={entry.toId} onChange={(event) => edit({ toId: event.target.value })} required>
              <option value="">Choose the account it enters</option>
              {accounts.map((account) => (
                <option key={account.account_id} value={account.account_id}>
                  {account.code} {account.name}
                </option>
              ))}
            </select>
          </label>
          <label>
            Date
            <input value={entry.date} onChange={(event) => edit({ date: event.target.value })} placeholder="YYYY-MM-DD" autoComplete="off" required />
          </label>
          <label>
            Amount
            <input className="amount" value={entry.amount} onChange={(event) => edit({ amount: event.target.value })} inputMode="decimal" autoComplete="off" required />
          </label>
          <label className="wide">
            Narrative
            <input value={entry.narrative} onChange={(event) => edit({ narrative: event.target.value })} autoComplete="off" />
          </label>
          </div>
        </div>
        <div className="pane-foot">
          <div className="actions">
            <button type="submit" className="primary" disabled={busy}>
              Post transfer <kbd>Enter</kbd>
            </button>
          </div>
        </div>
      </form>
    </main>
  );
}
