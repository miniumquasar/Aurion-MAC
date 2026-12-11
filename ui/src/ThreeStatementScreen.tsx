import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { CashFlowReport } from "./generated/CashFlowReport";
import type { CashFlowSection } from "./generated/CashFlowSection";
import type { StatementReport } from "./generated/StatementReport";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { codeOf, isTotal } from "./StatementScreen";

type Tab = "profit_and_loss" | "balance_sheet" | "cash_flow";

const TABS: { tab: Tab; label: string }[] = [
  { tab: "profit_and_loss", label: "Profit and loss" },
  { tab: "balance_sheet", label: "Balance sheet" },
  { tab: "cash_flow", label: "Cash flow" },
];

const SECTIONS: Record<CashFlowSection, { head: string; total: string }> = {
  operating: { head: "Operating activities", total: "Net cash from operating activities" },
  investing: { head: "Investing activities", total: "Net cash from investing activities" },
  financing: { head: "Financing activities", total: "Net cash from financing activities" },
};

// The three statements of one run: all for the same dates, or none.
type Model = { profit: StatementReport; balance: StatementReport; cash: CashFlowReport };

export function StatementRows({ report }: { report: StatementReport }) {
  return (
    <>
      {report.lines.map((line) => (
        <tr key={line.cell.row_key} className={isTotal(line) ? "total-line" : undefined}>
          <td className="name">{codeOf(line)}</td>
          <th scope="row">{line.label}</th>
          <td className="amount">{line.display}</td>
        </tr>
      ))}
    </>
  );
}

export function CashFlowRows({ cash }: { cash: CashFlowReport }) {
  return (
    <>
      {cash.sections.flatMap((group) => [
        <tr key={`${group.section}-head`} className="total-line">
          <th scope="row" colSpan={3}>
            {SECTIONS[group.section].head}
          </th>
        </tr>,
        group.section !== "operating" ? null : (
          <tr key="operating-result">
            <td className="name" />
            <th scope="row">Result for the period</th>
            <td className="amount">{cash.result}</td>
          </tr>
        ),
        // Keyed by position: an account code is free text and could equal a fixed row's key.
        ...group.rows.map((row, index) => (
          <tr key={`${group.section}-row-${index}`}>
            <td className="name">{row.row_key === "year_end_transfer" ? "" : row.row_key}</td>
            <th scope="row">{row.label}</th>
            <td className="amount">{row.amount}</td>
          </tr>
        )),
        <tr key={`${group.section}-total`} className="total-line">
          <th scope="row" colSpan={2}>
            {SECTIONS[group.section].total}
          </th>
          <td className="amount">{group.total}</td>
        </tr>,
      ])}
      <tr key="net" className="total-line">
        <th scope="row" colSpan={2}>
          Net change in cash
        </th>
        <td className="amount">{cash.net_change}</td>
      </tr>
    </>
  );
}

// The Three-statement model screen: the profit and loss, the balance sheet and
// the cash flow of one period, with the check that the cash flow explains the
// movement of cash. It reads only; every figure is the kernel's text.
export function ThreeStatementScreen({ active, titleId }: ScreenProps) {
  const [from, setFrom] = useState(() => `${new Date().getFullYear()}-01-01`);
  const [to, setTo] = useState(today);
  const [model, setModel] = useState<Model | undefined>(undefined);
  const [tab, setTab] = useState<Tab>("profit_and_loss");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // The dates the statements on screen were run for.
  const shown = useRef<{ from: string; to: string } | undefined>(undefined);
  // Counts the runs: a reply that a later run overtook is dropped.
  const asked = useRef(0);

  const run = useCallback(async (start: string, end: string, announce: boolean) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const [profit, balance, cash] = await Promise.all([
      send({ command: "profit_and_loss", args: { from: start, to: end } }, "statement"),
      send({ command: "balance_sheet", args: { as_at: end } }, "statement"),
      send({ command: "cash_flow_statement", args: { from: start, to: end } }, "cash_flow"),
    ]);
    if (turn !== asked.current) {
      return;
    }
    // One refusal refuses the run: three statements of different dates would mislead.
    if (!profit.ok) {
      setNotice({ kind: "refused", code: profit.code, detail: profit.detail });
      return;
    }
    if (!balance.ok) {
      setNotice({ kind: "refused", code: balance.code, detail: balance.detail });
      return;
    }
    if (!cash.ok) {
      setNotice({ kind: "refused", code: cash.code, detail: cash.detail });
      return;
    }
    shown.current = { from: start, to: end };
    setModel({ profit: profit.value, balance: balance.value, cash: cash.value });
    if (announce) {
      setNotice({ kind: "done", text: `Three statements from ${cash.value.from} to ${cash.value.to}.` });
    }
  }, []);

  // Statements already on screen are read again when the screen is shown.
  useEffect(() => {
    if (active && shown.current !== undefined) {
      void run(shown.current.from, shown.current.to, false);
    }
  }, [active, run]);

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void run(from, to, true);
  };

  const cash = model?.cash;
  const passes = cash?.check === "pass";
  const tabLabel = TABS.find((candidate) => candidate.tab === tab)?.label ?? "";

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Three-statement model
        </h1>
        <form className="fields" onSubmit={onSubmit} aria-label="Three-statement model dates">
          <label>
            From
            <input value={from} onChange={(event) => setFrom(event.target.value)} placeholder="YYYY-MM-DD" autoComplete="off" inputMode="numeric" />
          </label>
          <label>
            To
            <input value={to} onChange={(event) => setTo(event.target.value)} placeholder="YYYY-MM-DD" autoComplete="off" inputMode="numeric" />
          </label>
          <button type="submit" className="primary">
            Run
          </button>
        </form>
        <span className={cash === undefined ? "status status-pending" : "status status-pass"}>
          {cash === undefined ? "Not run" : `${cash.from} to ${cash.to}`}
        </span>
      </header>
      <p className="summary">One period, three statements.</p>
      <Notices notice={notice} />

      {cash === undefined ? null : (
        <dl className="stats" aria-label={`Cash flow from ${cash.from} to ${cash.to}, in ${cash.currency}`}>
          <div className="stat">
            <dt>Result</dt>
            <dd>{cash.result}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Net change in cash</dt>
            <dd>{cash.net_change}</dd>
          </div>
          <div className="stat">
            <dt>Closing cash</dt>
            <dd>{cash.closing_cash}</dd>
          </div>
          <div className="stat">
            <dt>Check</dt>
            <dd className="stat-words">{passes ? "Reconciles" : "Does not reconcile"}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-label="Statements">
          <div className="tabs" role="tablist" aria-label="Statements">
            {TABS.map((entry) => (
              <button key={entry.tab} type="button" role="tab" className="tab" aria-selected={tab === entry.tab} onClick={() => setTab(entry.tab)}>
                {entry.label}
              </button>
            ))}
          </div>
          {model === undefined ? (
            <p className="pane-empty">Choose the dates and run the statements.</p>
          ) : (
            <table aria-label={tab === "balance_sheet" ? `Balance sheet as at ${model.balance.to}` : `${tabLabel} from ${model.cash.from} to ${model.cash.to}`}>
              <thead>
                <tr>
                  <th scope="col">Code</th>
                  <th scope="col">Line</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                </tr>
              </thead>
              <tbody>
                {tab === "cash_flow" ? <CashFlowRows cash={model.cash} /> : <StatementRows report={tab === "profit_and_loss" ? model.profit : model.balance} />}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-labelledby="cash-reconciliation-title">
          <div className="pane-body">
            <h2 id="cash-reconciliation-title">Cash reconciliation</h2>
            {cash === undefined ? null : (
              <>
                <table aria-labelledby="cash-reconciliation-title">
                  <tbody>
                    <tr>
                      <th scope="row">Opening cash</th>
                      <td className="amount">{cash.opening_cash}</td>
                    </tr>
                    <tr>
                      <th scope="row">Net change in cash</th>
                      <td className="amount">{cash.net_change}</td>
                    </tr>
                    <tr>
                      <th scope="row">Closing cash</th>
                      <td className="amount">{cash.closing_cash}</td>
                    </tr>
                    <tr className="total-line">
                      <th scope="row">Difference</th>
                      <td className="amount">{cash.difference}</td>
                    </tr>
                  </tbody>
                </table>
                <span className={passes ? "status status-pass" : "status status-fail"}>{passes ? "Pass" : "Fail"}</span>
              </>
            )}
            <p className="hint">
              Bank control and Cash-class accounts are cash. Non-current assets are investing; non-current liabilities and equity are financing; the rest
              is operating. Change a class on the Accounts screen.
            </p>
          </div>
        </aside>
      </div>
    </main>
  );
}
