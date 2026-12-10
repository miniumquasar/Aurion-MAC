import { useCallback, useEffect, useState } from "react";
import type { FormEvent } from "react";

import type { DrillProps, ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { TrialBalanceReport } from "./generated/TrialBalanceReport";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The Trial balance screen. Every figure on it is text written by the
// kernel, the total included; the screen only joins account ids to their
// codes and names.
export function TrialBalanceScreen({ active, titleId, onDrill }: ScreenProps & DrillProps) {
  const [from, setFrom] = useState(() => `${new Date().getFullYear()}-01-01`);
  const [to, setTo] = useState(today);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [report, setReport] = useState<TrialBalanceReport | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);

  const loadAccounts = useCallback(async () => {
    const reply = await send({ command: "list_accounts", args: {} }, "account_list");
    if (reply.ok) {
      setAccounts(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void loadAccounts();
    }
  }, [active, loadAccounts]);

  const run = async () => {
    const reply = await send({ command: "trial_balance", args: { from, to } }, "trial_balance");
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code });
      return;
    }
    setReport(reply.value);
    await loadAccounts();
    const rows = reply.value.rows.length;
    setNotice({
      kind: "done",
      text: `Trial balance from ${reply.value.from} to ${reply.value.to}: ${rows} ${rows === 1 ? "account" : "accounts"}.`,
    });
  };

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void run();
  };

  const byId = new Map<string, AccountRecord>(accounts.map((account) => [account.account_id, account]));

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Trial balance
        </h1>
        <form className="fields" onSubmit={onSubmit} aria-label="Trial balance range">
          <label>
            From
            <input value={from} onChange={(event) => setFrom(event.target.value)} placeholder="YYYY-MM-DD" autoComplete="off" inputMode="numeric" />
          </label>
          <label>
            To
            <input value={to} onChange={(event) => setTo(event.target.value)} placeholder="YYYY-MM-DD" autoComplete="off" inputMode="numeric" />
          </label>
          <button type="submit" className="primary">
            Run <kbd>Enter</kbd>
          </button>
        </form>
        <span className={report === undefined ? "status status-pending" : "status status-pass"}>
          {report === undefined ? "Not run" : `${report.from} to ${report.to}`}
        </span>
      </header>
      <p className="summary">
        Both dates are included. A range from 0001-01-01 gives the balances at its end date. Enter on a row opens its
        postings.
      </p>
      <Notices notice={notice} />

      {report !== undefined && (
        <dl className="stats" aria-label="Trial balance totals">
          <div className="stat stat-key">
            <dt>Total (debits less credits)</dt>
            <dd>{report.total}</dd>
          </div>
          <div className="stat">
            <dt>Accounts</dt>
            <dd className="stat-words">{report.rows.length}</dd>
          </div>
        </dl>
      )}

      <section className="pane" aria-label="Trial balance">
        {report === undefined ? (
          <p className="pane-empty">Choose the dates and run the trial balance.</p>
        ) : (
        <table aria-label={`Trial balance from ${report.from} to ${report.to}`}>
          <thead>
            <tr>
              <th scope="col">Code</th>
              <th scope="col">Name</th>
              <th scope="col" className="amount">
                Debit
              </th>
              <th scope="col" className="amount">
                Credit
              </th>
            </tr>
          </thead>
          <tbody>
            {report.rows.map((row) => {
              const account = byId.get(row.account_id);
              const rowId = `trial-balance-row-${row.account_id}`;
              const open = () =>
                onDrill({
                  target: {
                    target: "account",
                    value: { account_id: row.account_id, from: report.from, to: report.to },
                  },
                  title: `Postings of ${account?.code ?? row.account_id} ${account?.name ?? ""} from ${report.from} to ${report.to}`,
                  back: "trial_balance",
                  backFocusId: rowId,
                });
              return (
                <tr
                  key={row.account_id}
                  id={rowId}
                  tabIndex={0}
                  className="row-action"
                  onClick={open}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && event.target === event.currentTarget) {
                      event.preventDefault();
                      open();
                    }
                  }}
                >
                  <th scope="row">{account?.code ?? row.account_id}</th>
                  <td>{account?.name ?? ""}</td>
                  <td className="amount">{row.debit}</td>
                  <td className="amount">{row.credit}</td>
                </tr>
              );
            })}
          </tbody>
          <tfoot>
            <tr>
              <th scope="row" colSpan={2}>
                Total (debits less credits)
              </th>
              <td className="amount" colSpan={2}>
                {report.total}
              </td>
            </tr>
          </tfoot>
        </table>
        )}
      </section>
    </main>
  );
}
