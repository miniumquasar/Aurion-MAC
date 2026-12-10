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
  const [tab, setTab] = useState<"open" | "matched" | "history">("open");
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
  const shown = tab === "open" ? unmatched : matched;
  const stateWord = status === undefined ? "Not saved" : status.state === "draft" ? "Draft" : "Finalised";

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Reconcile
        </h1>
        <label className="page-head-field">
          <span className="visually-hidden">Bank account</span>
          <select id="reconcile-bank" value={bankId} onChange={(event) => chooseBank(event.target.value)}>
            <option value="">Choose a bank account</option>
            {bankAccounts.map((account) => (
              <option key={account.account_id} value={account.account_id}>
                {account.code} {account.name}
              </option>
            ))}
          </select>
        </label>
        <span className={status?.state === "finalised" ? "status status-pass" : "status status-pending"}>{stateWord}</span>
      </header>
      <p className="summary">
        Enter on a statement line shows the ledger items that could match it; Enter on one confirms the match, or code the
        line. The difference must be zero before you can finalise. A finalised reconciliation is never changed.
      </p>
      <Notices notice={notice} />

      <dl className="stats" aria-label="Where this reconciliation stands">
        <div className="stat">
          <dt>Balance on the statement</dt>
          <dd>{status?.statement_balance ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Ledger balance{status === undefined ? "" : ` at ${status.statement_date}`}</dt>
          <dd>{status?.ledger_balance ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Ledger items not yet matched</dt>
          <dd>{status?.unreconciled_total ?? "–"}</dd>
        </div>
        <div className="stat stat-key">
          <dt>Difference</dt>
          <dd>{status?.difference ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Statement lines</dt>
          <dd className="stat-words">
            {unmatched.length} to match, {matched.length} matched
          </dd>
        </div>
      </dl>

      <div className="workbench">
        <section className="pane" aria-labelledby="unmatched-title">
          <div className="tabs" role="tablist" aria-label="Statement lines">
            <button type="button" role="tab" className="tab" aria-selected={tab === "open"} onClick={() => setTab("open")}>
              Needs you <span className="count">{unmatched.length}</span>
            </button>
            <button type="button" role="tab" className="tab" aria-selected={tab === "matched"} onClick={() => setTab("matched")}>
              Matched <span className="count">{matched.length}</span>
            </button>
            <button type="button" role="tab" className="tab" aria-selected={tab === "history"} onClick={() => setTab("history")}>
              Reconciliations <span className="count">{history.length}</span>
            </button>
          </div>
          <h2 id="unmatched-title" tabIndex={-1} className="visually-hidden">
            {tab === "open" ? "Lines to match" : tab === "matched" ? "Matched lines" : "Reconciliations of this account"}
          </h2>
          {tab === "history" ? (
            history.length === 0 ? (
              <p className="pane-empty">{bankId === "" ? "Choose a bank account." : "None yet."}</p>
            ) : (
              <table aria-labelledby="unmatched-title">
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
            )
          ) : shown.length === 0 ? (
            <p className="pane-empty">
              {bankId === "" ? "Choose a bank account." : tab === "open" ? "Every stored line is matched." : "No line is matched yet."}
            </p>
          ) : (
            <table aria-labelledby="unmatched-title">
              <thead>
                <tr>
                  <th scope="col">Date</th>
                  <th scope="col">Bank narrative</th>
                  <th scope="col">Reference</th>
                  <th scope="col" className="amount">
                    Money in
                  </th>
                  <th scope="col" className="amount">
                    Money out
                  </th>
                  <th scope="col">{tab === "open" ? <span className="visually-hidden">Choose</span> : "Match"}</th>
                </tr>
              </thead>
              <tbody>
                {shown.map((line) => {
                  const act = tab === "open" ? () => void choose(line) : () => void unmatch(line);
                  return (
                    <tr
                      key={line.line_id}
                      tabIndex={0}
                      className={chosen?.line_id === line.line_id ? "row-action row-current" : "row-action"}
                      aria-selected={chosen?.line_id === line.line_id}
                      aria-label={
                        tab === "open"
                          ? `Line of ${line.amount} on ${line.date}. Press Enter to choose it.`
                          : `Matched line of ${line.amount} on ${line.date}. Press Enter to remove its match.`
                      }
                      onClick={tab === "open" ? act : undefined}
                      onKeyDown={onEnter(act)}
                    >
                      <td>{line.date}</td>
                      <td className="narrative">{line.description}</td>
                      <td>{line.reference ?? ""}</td>
                      <td className="amount">{isMoneyOut(line) ? "" : line.amount}</td>
                      <td className="amount">{isMoneyOut(line) ? line.amount : ""}</td>
                      <td>
                        {tab === "open" ? (
                          <button type="button" disabled={busy} onClick={act} tabIndex={-1} aria-label={`Choose the line of ${line.amount} on ${line.date}`}>
                            Choose
                          </button>
                        ) : (
                          <button type="button" disabled={busy} onClick={act} tabIndex={-1} aria-label={`Remove match ${line.match_id} of the line of ${line.amount} on ${line.date}`}>
                            Remove match {line.match_id}
                          </button>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The chosen line and the statement">
          {chosen === undefined ? (
            <div className="pane-body">
              <h2>Line</h2>
              <p className="pane-empty">Choose a line under Needs you to see what could match it.</p>
            </div>
          ) : (
            <div className="pane-body">
              <h2 id="reconcile-chosen-title" tabIndex={-1}>
                {chosen.description}
              </h2>
              <dl className="facts">
                <dt>Date</dt>
                <dd>{chosen.date}</dd>
                <dt>{isMoneyOut(chosen) ? "Money out" : "Money in"}</dt>
                <dd className="amount">{chosen.amount}</dd>
              </dl>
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
            </div>
          )}

          <form
            className="pane-foot"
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
              <button type="submit" disabled={busy || bankId === ""}>
                Save and show the difference <kbd>Enter</kbd>
              </button>
              <button type="button" className="primary" onClick={() => void finalise()} disabled={busy || status === undefined || status.state === "finalised"}>
                Finalise <kbd>Ctrl+Enter</kbd>
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
