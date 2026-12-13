import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { ExchangeDrafts } from "./generated/ExchangeDrafts";
import type { ExchangeReceipt } from "./generated/ExchangeReceipt";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const NOTES: Record<string, string> = {
  DateUnparseable: "The date does not read; not stored.",
  AmountUnparseable: "The amount does not read; not stored.",
  CurrencyMismatch: "Not in the book's currency; not stored.",
  DateLocked: "Dated in a locked period; not stored.",
  DraftVoid: "A later version of a voided draft; not applied.",
  DraftTaken: "A later version of a draft already in the bank statement; not applied.",
  ReverseIfPosted: "Voided in OmniFinance after it was taken; reverse its posting if it was coded.",
};

// The one-way OmniFinance import (plan section 35, C4). A batch file is checked whole before
// anything is written; each bank transaction waits here as a draft until a person takes it into
// its bank statement, where it is coded and matched like any other line. AURION sends nothing back.
export function ExchangeScreen({ active, titleId }: ScreenProps) {
  const [view, setView] = useState<ExchangeDrafts | undefined>(undefined);
  const [banks, setBanks] = useState<AccountRecord[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [receipt, setReceipt] = useState<ExchangeReceipt | undefined>(undefined);
  const [path, setPath] = useState("");
  const [organisation, setOrganisation] = useState("");
  const [external, setExternal] = useState("");
  const [bankId, setBankId] = useState("");
  const [chosen, setChosen] = useState<number[]>([]);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "exchange_drafts", args: {} }, "exchange_drafts");
    if (reply.ok) {
      setView(reply.value);
      setChosen([]);
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
    const accounts = await send({ command: "list_accounts", args: {} }, "account_list");
    if (accounts.ok) {
      setBanks(accounts.value.filter((account) => account.active && account.flags.includes("control_bank")));
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const once = (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    void work().finally(() => {
      inFlight.current = false;
    });
  };

  const importBatch = (event: FormEvent) => {
    event.preventDefault();
    once(async () => {
      const links = external.trim() !== "" && bankId !== "" ? [{ external: external.trim(), bank_account: bankId }] : [];
      const args = {
        file_path: path,
        bank_accounts: links,
        ...(view?.organisation == null && organisation.trim() !== "" ? { organisation: organisation.trim() } : {}),
      };
      const reply = await send({ command: "import_exchange_batch", args }, "exchange_receipt");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setReceipt(reply.value);
      setExternal("");
      setNotice({
        kind: "done",
        text: reply.value.already_imported
          ? `Batch ${reply.value.sequence} was imported before; nothing changed.`
          : `Batch ${reply.value.sequence} imported.`,
      });
      await reload();
    });
  };

  const take = () => {
    once(async () => {
      const reply = await send({ command: "take_exchange_drafts", args: { draft_ids: chosen } }, "exchange_taken");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({
        kind: "done",
        text: `${reply.value.taken} taken; ${reply.value.new_lines} new statement lines, ${reply.value.duplicates} already there.`,
      });
      await reload();
    });
  };

  const toggle = (id: number) => setChosen((ids) => (ids.includes(id) ? ids.filter((other) => other !== id) : [...ids, id]));
  const bankName = (id: string) => {
    const bank = banks.find((account) => account.account_id === id);
    return bank === undefined ? id : `${bank.code} ${bank.name}`;
  };

  return (
    <main className="screen" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          OmniFinance import
        </h1>
      </header>
      <p className="summary">
        Reads OmniFinance batch files one way. Every bank transaction waits here as a draft; nothing posts until a person
        takes it into its bank statement and codes it there. A line voided in OmniFinance after it was taken is marked
        Reverse if posted: reverse its posting yourself if it was coded.
      </p>
      <Notices notice={notice} />

      {view !== undefined && (
        <dl className="facts" aria-label="Exchange">
          <dt>Organisation</dt>
          <dd>{view.organisation ?? "Not mapped yet"}</dd>
          <dt>Last batch</dt>
          <dd>{view.last_sequence === 0 ? "None yet" : view.last_sequence}</dd>
          <dt>Bank accounts</dt>
          <dd>
            {view.bank_accounts.length === 0
              ? "None mapped"
              : view.bank_accounts.map((link) => `${link.external} to ${bankName(link.bank_account)}`).join("; ")}
          </dd>
        </dl>
      )}

      <form className="panel" onSubmit={importBatch} aria-label="Import a batch">
        <div className="fields">
          <label className="wide">
            Batch file path
            <input value={path} onChange={(event) => setPath(event.target.value)} autoComplete="off" required />
          </label>
          {view?.organisation == null && (
            <label>
              OmniFinance organisation (set once)
              <input value={organisation} onChange={(event) => setOrganisation(event.target.value)} autoComplete="off" />
            </label>
          )}
        </div>
        <div className="fields">
          <label>
            Map an OmniFinance bank account
            <input value={external} onChange={(event) => setExternal(event.target.value)} autoComplete="off" />
          </label>
          <label>
            To this book's bank account
            <select value={bankId} onChange={(event) => setBankId(event.target.value)}>
              <option value="">Choose a bank account</option>
              {banks.map((account) => (
                <option key={account.account_id} value={account.account_id}>
                  {account.code} {account.name}
                </option>
              ))}
            </select>
          </label>
        </div>
        <div className="actions">
          <button type="submit" className="primary">
            Import batch
          </button>
        </div>
      </form>

      {receipt !== undefined && !receipt.already_imported && (
        <section className="panel" aria-labelledby="exchange-receipt-title">
          <h2 id="exchange-receipt-title">Batch {receipt.sequence}</h2>
          <p>
            {receipt.new} new, {receipt.updated} updated, {receipt.voided} voided, {receipt.duplicates} duplicates,{" "}
            {receipt.stale} older versions ignored.
          </p>
          {receipt.notes.length > 0 && (
            <table aria-label="Records not taken as they stand">
              <thead>
                <tr>
                  <th scope="col">Record</th>
                  <th scope="col">Reference</th>
                  <th scope="col">Why</th>
                </tr>
              </thead>
              <tbody>
                {receipt.notes.map((note) => (
                  <tr key={`${note.row}-${note.external_ref}`}>
                    <td>{note.row}</td>
                    <td>{note.external_ref}</td>
                    <td>{NOTES[note.code] ?? note.code}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>
      )}

      <section className="pane" aria-labelledby="exchange-drafts-title">
        <div className="pane-body">
          <h2 id="exchange-drafts-title">Drafts</h2>
        </div>
        {view === undefined || view.drafts.length === 0 ? (
          <p className="pane-empty">No draft is waiting.</p>
        ) : (
          <>
            <table aria-labelledby="exchange-drafts-title">
              <thead>
                <tr>
                  <th scope="col">Take</th>
                  <th scope="col">Date</th>
                  <th scope="col">Bank account</th>
                  <th scope="col">Description</th>
                  <th scope="col">Reference</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col">State</th>
                </tr>
              </thead>
              <tbody>
                {view.drafts.map((draft) => (
                  <tr key={draft.draft_id}>
                    <td>
                      {draft.state === "draft" && (
                        <input
                          type="checkbox"
                          aria-label={`Take ${draft.reference}`}
                          checked={chosen.includes(draft.draft_id)}
                          onChange={() => toggle(draft.draft_id)}
                        />
                      )}
                    </td>
                    <th scope="row">{draft.date}</th>
                    <td>{banks.find((account) => account.account_id === draft.bank_account)?.code ?? draft.bank_account}</td>
                    <td className="narrative">{draft.description}</td>
                    <td>{draft.reference}</td>
                    <td className="amount">{draft.amount}</td>
                    <td>{draft.review ? "Reverse if posted" : "Open"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
            <div className="pane-foot actions">
              <button type="button" className="primary" disabled={chosen.length === 0} onClick={take}>
                Take into bank statement
              </button>
            </div>
          </>
        )}
      </section>
    </main>
  );
}
