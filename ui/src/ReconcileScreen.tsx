import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { BankLineRecord } from "./generated/BankLineRecord";
import type { CandidateRecord } from "./generated/CandidateRecord";
import type { ReconciliationRecord } from "./generated/ReconciliationRecord";
import type { TaxCodeRecord } from "./generated/TaxCodeRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// Money out is written with a minus sign by the kernel; the sign picks which
// accounts a coded line can go to. No figure is computed here.
function isMoneyOut(line: BankLineRecord): boolean {
  return line.amount.startsWith("-");
}

// A table row that Tab reaches and Enter acts on, as the aged lists do.
function onEnter(action: () => void) {
  return (event: KeyboardEvent<HTMLElement>) => {
    if (event.key === "Enter") {
      event.preventDefault();
      action();
    }
  };
}

// The Reconcile screen. A bank account's statement lines are listed. Choose a
// line to see the ledger items that could match it, and confirm one; or code a
// line with no ledger item into a tax-inclusive bank spend or receipt, which
// posts it and matches it in one step; or remove a match you made. Then type the
// balance on the statement and its date: the kernel shows the ledger balance,
// the items not yet matched and the difference, and finalises only when the
// difference is zero. Every figure on the screen was written by the kernel.
export function ReconcileScreen({ active, titleId }: ScreenProps) {
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [codes, setCodes] = useState<TaxCodeRecord[]>([]);
  const [bankId, setBankId] = useState("");
  const [lines, setLines] = useState<BankLineRecord[]>([]);
  const [chosen, setChosen] = useState<BankLineRecord | undefined>(undefined);
  const [candidates, setCandidates] = useState<CandidateRecord[]>([]);
  const [codeAccount, setCodeAccount] = useState("");
  const [codeTax, setCodeTax] = useState("");
  const [codeNarrative, setCodeNarrative] = useState("");
  const [statementDate, setStatementDate] = useState(today);
  const [statementBalance, setStatementBalance] = useState("");
  const [status, setStatus] = useState<ReconciliationRecord | undefined>(undefined);
  const [history, setHistory] = useState<ReconciliationRecord[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // One key for each statement line being coded: a repeat of the same click
  // reuses it, so the kernel returns the first receipt.
  const codeKeys = useRef<Record<string, string>>({});

  const bankAccounts = accounts.filter((account) => account.active && account.flags.includes("control_bank"));
  const lineType = chosen !== undefined && !isMoneyOut(chosen) ? "income" : "expense";
  const codingAccounts = accounts.filter((account) => account.active && account.type === lineType);

  const loadBank = useCallback(async (bank: string) => {
    if (bank === "") {
      setLines([]);
      setHistory([]);
      return;
    }
    const lineReply = await send({ command: "list_statement_lines", args: { bank_account: bank, state: "all" } }, "statement_line_list");
    if (lineReply.ok) {
      setLines(lineReply.value);
    } else {
      setNotice({ kind: "refused", code: lineReply.code, detail: lineReply.detail });
    }
    const historyReply = await send({ command: "list_reconciliations", args: { bank_account: bank } }, "reconciliation_list");
    if (historyReply.ok) {
      setHistory(historyReply.value);
    }
  }, []);

  const reload = useCallback(async () => {
    const accountReply = await send({ command: "list_accounts", args: {} }, "account_list");
    if (accountReply.ok) {
      setAccounts(accountReply.value);
    }
    const codeReply = await send({ command: "list_tax_codes", args: {} }, "tax_code_list");
    if (codeReply.ok) {
      setCodes(codeReply.value.filter((code) => code.state === "active"));
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
      void loadBank(bankId);
    }
    // The lines are read when the screen is opened and when the account changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, reload]);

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

  const chooseBank = (id: string) => {
    setBankId(id);
    setChosen(undefined);
    setCandidates([]);
    setStatus(undefined);
    void loadBank(id);
  };

  const choose = (line: BankLineRecord) =>
    guarded(async () => {
      setChosen(line);
      setCodeAccount("");
      setCodeTax("");
      setCodeNarrative("");
      const reply = await send({ command: "find_candidates", args: { line_id: line.line_id } }, "candidate_list");
      if (reply.ok) {
        setCandidates(reply.value);
        setNotice({
          kind: "done",
          text: `${reply.value.length} candidate(s) for the line of ${line.amount} on ${line.date}. A candidate is only a suggestion until you confirm it.`,
        });
      } else {
        setCandidates([]);
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
      setTimeout(() => document.getElementById("reconcile-candidates")?.focus(), 0);
    });

  const confirm = (candidate: CandidateRecord) =>
    guarded(async () => {
      if (chosen === undefined) {
        return;
      }
      const reply = await send(
        { command: "confirm_match", args: { line_ids: [chosen.line_id], postings: [candidate.posting] } },
        "match_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({ kind: "done", text: `Matched the line of ${chosen.amount} with ${candidate.journal_code}-${candidate.number} (match ${reply.value.match_id}).` });
      setChosen(undefined);
      setCandidates([]);
      await loadBank(bankId);
      document.getElementById("unmatched-title")?.focus();
    });

  const code = (event: FormEvent) => {
    event.preventDefault();
    void guarded(async () => {
      if (chosen === undefined) {
        return;
      }
      const lineKey = (codeKeys.current[chosen.line_id] ??= crypto.randomUUID());
      const reply = await send(
        {
          command: "code_statement_line",
          args: {
            line_id: chosen.line_id,
            account_id: codeAccount,
            tax_code_id: codeTax,
            narrative: codeNarrative,
            tracking: [],
            idempotency_key: lineKey,
          },
        },
        "coding_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({
        kind: "done",
        text: `Posted ${reply.value.commit.journal_code}-${reply.value.commit.number} for the line of ${chosen.amount} and matched it (match ${reply.value.match_id}).`,
      });
      setChosen(undefined);
      setCandidates([]);
      await loadBank(bankId);
      document.getElementById("unmatched-title")?.focus();
    });
  };

  const unmatch = (line: BankLineRecord) =>
    guarded(async () => {
      if (line.match_id === undefined) {
        return;
      }
      const reply = await send({ command: "unmatch", args: { match_id: line.match_id } }, "match_receipt");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({ kind: "done", text: `Removed match ${line.match_id}; the line of ${line.amount} is free again.` });
      await loadBank(bankId);
      document.getElementById("unmatched-title")?.focus();
    });

  const save = (event: FormEvent) => {
    event.preventDefault();
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_reconciliation",
          args: {
            reconciliation_id: status !== undefined && status.state === "draft" ? status.reconciliation_id : undefined,
            bank_account: bankId,
            statement_date: statementDate,
            statement_balance: statementBalance,
          },
        },
        "reconciliation",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setStatus(reply.value);
      setNotice({
        kind: "done",
        text: `Reconciliation ${reply.value.reconciliation_id}: ledger ${reply.value.ledger_balance}, not yet matched ${reply.value.unreconciled_total}, statement ${reply.value.statement_balance}, difference ${reply.value.difference}.`,
      });
      await loadBank(bankId);
    });
  };

  const finalise = () =>
    guarded(async () => {
      if (status === undefined) {
        return;
      }
      const reply = await send(
        { command: "finalise_reconciliation", args: { reconciliation_id: status.reconciliation_id } },
        "reconciliation",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setStatus(reply.value);
      setNotice({ kind: "done", text: `Reconciliation ${reply.value.reconciliation_id} is finalised.` });
      await loadBank(bankId);
    });

  const unmatched = lines.filter((line) => !line.matched);
  const matched = lines.filter((line) => line.matched);

  return (
    <main className="screen" hidden={!active}>
      <h1 id={titleId} tabIndex={-1}>
        Reconcile
      </h1>
      <p className="summary">
        Tab to a statement line and press Enter to choose it, then Tab to a ledger item and press Enter to confirm the match,
        or code the line below. Enter on a matched line removes its match. Then type the balance on the statement: the
        difference must be zero before you can finalise; Ctrl+Enter in the statement fields finalises. A finalised reconciliation is never changed.
      </p>
      <Notices notice={notice} />

      <section className="panel" aria-labelledby="reconcile-bank-title">
        <h2 id="reconcile-bank-title">Bank account</h2>
        <div className="fields">
          <label>
            Bank account
            <select id="reconcile-bank" value={bankId} onChange={(event) => chooseBank(event.target.value)}>
              <option value="">Choose a bank account</option>
              {bankAccounts.map((account) => (
                <option key={account.account_id} value={account.account_id}>
                  {account.code} {account.name}
                </option>
              ))}
            </select>
          </label>
        </div>
      </section>

      <h2 id="unmatched-title" tabIndex={-1}>
        Lines to match
      </h2>
      {unmatched.length === 0 ? (
        <p className="summary">{bankId === "" ? "Choose a bank account." : "Every stored line is matched."}</p>
      ) : (
        <table aria-labelledby="unmatched-title">
          <thead>
            <tr>
              <th scope="col">Date</th>
              <th scope="col">Description</th>
              <th scope="col">Reference</th>
              <th scope="col" className="amount">
                Amount
              </th>
              <th scope="col">
                <span className="visually-hidden">Choose</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {unmatched.map((line) => (
              <tr
                key={line.line_id}
                tabIndex={0}
                className="row-action"
                aria-selected={chosen?.line_id === line.line_id}
                aria-label={`Line of ${line.amount} on ${line.date}. Press Enter to choose it.`}
                onClick={() => void choose(line)}
                onKeyDown={onEnter(() => void choose(line))}
              >
                <td>{line.date}</td>
                <td>{line.description}</td>
                <td>{line.reference ?? ""}</td>
                <td className="amount">{line.amount}</td>
                <td>
                  <button type="button" disabled={busy} onClick={() => void choose(line)} tabIndex={-1} aria-label={`Choose the line of ${line.amount} on ${line.date}`}>
                    Choose
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}

      {chosen !== undefined && (
        <section className="panel" aria-labelledby="reconcile-chosen-title">
          <h2 id="reconcile-chosen-title" tabIndex={-1}>
            Line of {chosen.amount} on {chosen.date}: {chosen.description}
          </h2>
          <h3 id="reconcile-candidates" tabIndex={-1}>
            Ledger items that could match
          </h3>
          {candidates.length === 0 ? (
            <p className="summary">No ledger item has this amount within the match window. Code the line below.</p>
          ) : (
            <table aria-labelledby="reconcile-candidates">
              <thead>
                <tr>
                  <th scope="col">Document</th>
                  <th scope="col">Date</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col">Meets</th>
                  <th scope="col">
                    <span className="visually-hidden">Confirm</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {candidates.map((candidate) => (
                  <tr
                    key={`${candidate.posting.document_id}-${candidate.posting.posting_index}`}
                    tabIndex={0}
                    className="row-action"
                    aria-label={`${candidate.journal_code}-${candidate.number} of ${candidate.amount}. Press Enter to confirm the match.`}
                    onKeyDown={onEnter(() => void confirm(candidate))}
                  >
                    <th scope="row">
                      {candidate.journal_code}-{candidate.number}
                    </th>
                    <td>{candidate.date}</td>
                    <td className="amount">{candidate.amount}</td>
                    <td>{candidate.criteria.join(", ")}</td>
                    <td>
                      <button type="button" className="primary" disabled={busy} onClick={() => void confirm(candidate)} tabIndex={-1} aria-label={`Confirm the match with ${candidate.journal_code}-${candidate.number}`}>
                        Confirm match
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <form onSubmit={code} aria-label="Code this line">
            <h3>Code this line</h3>
            <p className="summary">
              The statement amount is the gross; tax is taken out of it with the code you choose, and the line is posted
              and matched in one step.
            </p>
            <div className="fields">
              <label>
                Account
                <select value={codeAccount} onChange={(event) => setCodeAccount(event.target.value)} required>
                  <option value="">Choose an account</option>
                  {codingAccounts.map((account) => (
                    <option key={account.account_id} value={account.account_id}>
                      {account.code} {account.name}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Tax code
                <select value={codeTax} onChange={(event) => setCodeTax(event.target.value)} required>
                  <option value="">Choose a tax code</option>
                  {codes.map((taxCode) => (
                    <option key={taxCode.tax_code_id} value={taxCode.tax_code_id}>
                      {taxCode.name} ({taxCode.rate})
                    </option>
                  ))}
                </select>
              </label>
              <label className="wide">
                Narrative
                <input value={codeNarrative} onChange={(event) => setCodeNarrative(event.target.value)} autoComplete="off" />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy}>
                Post and match
              </button>
            </div>
          </form>
        </section>
      )}

      <h2 id="matched-title">Matched lines</h2>
      {matched.length === 0 ? (
        <p className="summary">No line is matched yet.</p>
      ) : (
        <table aria-labelledby="matched-title">
          <thead>
            <tr>
              <th scope="col">Date</th>
              <th scope="col">Description</th>
              <th scope="col" className="amount">
                Amount
              </th>
              <th scope="col">Match</th>
              <th scope="col">
                <span className="visually-hidden">Remove the match</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {matched.map((line) => (
              <tr
                key={line.line_id}
                tabIndex={0}
                className="row-action"
                aria-label={`Matched line of ${line.amount} on ${line.date}. Press Enter to remove its match.`}
                onKeyDown={onEnter(() => void unmatch(line))}
              >
                <td>{line.date}</td>
                <td>{line.description}</td>
                <td className="amount">{line.amount}</td>
                <td>{line.match_id}</td>
                <td>
                  <button type="button" disabled={busy} onClick={() => void unmatch(line)} tabIndex={-1} aria-label={`Remove the match of the line of ${line.amount} on ${line.date}`}>
                    Remove match
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}

      <form
        className="panel"
        onSubmit={save}
        aria-labelledby="statement-title"
        onKeyDown={(event) => {
          if ((event.ctrlKey || event.metaKey) && event.key === "Enter") {
            event.preventDefault();
            if (!event.repeat) {
              void finalise();
            }
          }
        }}
      >
        <h2 id="statement-title">Statement</h2>
        <div className="fields">
          <label>
            Statement date
            <input id="statement-date" value={statementDate} onChange={(event) => setStatementDate(event.target.value)} placeholder="YYYY-MM-DD" autoComplete="off" required />
          </label>
          <label>
            Balance on the statement
            <input className="amount" value={statementBalance} onChange={(event) => setStatementBalance(event.target.value)} inputMode="decimal" autoComplete="off" required />
          </label>
        </div>
        <div className="actions">
          <button type="submit" className="primary" disabled={busy || bankId === ""}>
            Save and show the difference <kbd>Enter</kbd>
          </button>
          <button type="button" className="primary" onClick={() => void finalise()} disabled={busy || status === undefined || status.state === "finalised"}>
            Finalise <kbd>Ctrl+Enter</kbd>
          </button>
        </div>
        {status !== undefined && (
          <table aria-label="The reconciliation equation">
            <tbody>
              <tr>
                <th scope="row">State</th>
                <td>{status.state === "draft" ? "Draft" : "Finalised"}</td>
              </tr>
              <tr>
                <th scope="row">Ledger balance at {status.statement_date}</th>
                <td className="amount">{status.ledger_balance}</td>
              </tr>
              <tr>
                <th scope="row">Ledger items not yet matched</th>
                <td className="amount">{status.unreconciled_total}</td>
              </tr>
              <tr>
                <th scope="row">Balance on the statement</th>
                <td className="amount">{status.statement_balance}</td>
              </tr>
              <tr>
                <th scope="row">Difference</th>
                <td className="amount">{status.difference}</td>
              </tr>
            </tbody>
          </table>
        )}
      </form>

      <h2 id="history-title">Reconciliations of this account</h2>
      {history.length === 0 ? (
        <p className="summary">None yet.</p>
      ) : (
        <table aria-labelledby="history-title">
          <thead>
            <tr>
              <th scope="col">No.</th>
              <th scope="col">Statement date</th>
              <th scope="col">State</th>
              <th scope="col" className="amount">
                Statement balance
              </th>
              <th scope="col" className="amount">
                Difference
              </th>
            </tr>
          </thead>
          <tbody>
            {history.map((item) => (
              <tr key={item.reconciliation_id}>
                <th scope="row">{item.reconciliation_id}</th>
                <td>{item.statement_date}</td>
                <td>{item.state === "draft" ? "Draft" : "Finalised"}</td>
                <td className="amount">{item.statement_balance}</td>
                <td className="amount">{item.difference}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </main>
  );
}
