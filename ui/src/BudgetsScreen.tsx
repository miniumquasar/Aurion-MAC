import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { BudgetFigures } from "./generated/BudgetFigures";
import type { BudgetReportView } from "./generated/BudgetReportView";
import type { BudgetRow } from "./generated/BudgetRow";
import type { BudgetVerdict } from "./generated/BudgetVerdict";
import type { FiscalYearRecord } from "./generated/FiscalYearRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const VERDICTS: Record<BudgetVerdict, { label: string; className: string }> = {
  favourable: { label: "Favourable", className: "status status-pass" },
  adverse: { label: "Adverse", className: "status status-fail" },
  on_budget: { label: "On budget", className: "status status-pending" },
};

// The months of one account as the person types them.
type Form = { accountId: string; months: string[] };

// The figure cells of a row, each the text the kernel wrote.
export function FigureCells({ figures }: { figures: BudgetFigures }) {
  const verdict = VERDICTS[figures.verdict];
  return (
    <>
      <td className="amount">{figures.budget}</td>
      <td className="amount">{figures.actual}</td>
      <td className="amount">{figures.variance}</td>
      <td className="amount">{figures.variance_percent ?? "n/a"}</td>
      <td>
        <span className={verdict.className}>{verdict.label}</span>
      </td>
    </>
  );
}

// The Budget against actual screen: the budget of a fiscal year beside the
// posted figures, from the start of the year through a month. A save adds a
// version of the budget; nothing here posts. Every amount, variance, percentage
// and verdict is the kernel's text; the screen computes none of them.
export function BudgetsScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [years, setYears] = useState<FiscalYearRecord[] | undefined>(undefined);
  const [yearId, setYearId] = useState("");
  const [report, setReport] = useState<BudgetReportView | undefined>(undefined);
  const [form, setForm] = useState<Form | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the report requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // The id of the element that takes focus after the next render.
  const focusTarget = useRef<string | undefined>(undefined);

  const load = useCallback(async (fiscalYearId: string, through: string | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "budget_against_actual", args: { fiscal_year_id: fiscalYearId, through } }, "budget_report");
    if (turn !== asked.current) {
      return undefined;
    }
    if (!reply.ok) {
      setReport(undefined);
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return undefined;
    }
    setReport(reply.value);
    return reply.value;
  }, []);

  useEffect(() => {
    if (!active) {
      return;
    }
    void (async () => {
      const list = await send({ command: "list_fiscal_years", args: {} }, "fiscal_year_list");
      if (!list.ok) {
        setNotice({ kind: "refused", code: list.code, detail: list.detail });
        return;
      }
      setYears(list.value.years);
      // The years come oldest first; the latest is the one chosen first.
      setYearId((current) => (current === "" ? (list.value.years.at(-1)?.fiscal_year_id ?? "") : current));
    })();
  }, [active]);

  // On activation and on a change of year the kernel picks the month: today's, kept inside the year.
  useEffect(() => {
    if (active && yearId !== "") {
      void load(yearId, null);
    }
  }, [active, yearId, load]);

  useEffect(() => {
    if (focusTarget.current !== undefined) {
      document.getElementById(focusTarget.current)?.focus();
      focusTarget.current = undefined;
    }
  });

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

  const rows = report?.rows ?? [];
  const chosen = form === undefined ? undefined : rows.find((row) => row.account_id === form.accountId);

  const choose = (row: BudgetRow) => {
    focusTarget.current = "budget-month-0";
    setForm({ accountId: row.account_id, months: row.months });
    setNotice({ kind: "done", text: `Loaded ${row.code} ${row.name} into the form.` });
  };

  const editMonth = (at: number, value: string) =>
    setForm((current) =>
      current === undefined ? current : { ...current, months: current.months.map((month, index) => (index === at ? value : month)) },
    );

  // The first month's text goes to every month as it is typed; no figure is worked out.
  const copyFirst = () =>
    setForm((current) => (current === undefined ? current : { ...current, months: current.months.map(() => current.months[0] ?? "") }));

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (report === undefined || form === undefined || chosen === undefined) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        { command: "save_budget", args: { fiscal_year_id: report.fiscal_year_id, account_id: form.accountId, months: form.months } },
        "budget_saved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the current version writes nothing: the kernel answers with that version.
      const { version } = reply.value;
      setNotice({
        kind: "done",
        text:
          version !== report.version
            ? `Saved the budget of ${chosen.code} ${chosen.name}, version ${version}. Nothing is posted.`
            : version === 0
              ? "Nothing to save: no month has an amount."
              : `Nothing changed; the budget stays at version ${version}.`,
      });
      const next = await load(report.fiscal_year_id, report.through);
      if (next !== undefined) {
        // The form shows the months as the kernel now holds them.
        const row = next.rows.find((candidate) => candidate.account_id === form.accountId);
        setForm(row === undefined ? undefined : { accountId: row.account_id, months: row.months });
      }
    });
  };

  const accountRow = (row: BudgetRow) => (
    <tr
      key={row.account_id}
      tabIndex={0}
      className={row.account_id === form?.accountId ? "row-action row-current" : "row-action"}
      aria-label={`${row.code} ${row.name}: budget ${row.figures.budget}, actual ${row.figures.actual}, ${VERDICTS[row.figures.verdict].label}. Press Enter to set its budget.`}
      onClick={() => choose(row)}
      onKeyDown={(event) => {
        if (event.key === "Enter") {
          event.preventDefault();
          choose(row);
        }
      }}
    >
      <td className="name">{row.code}</td>
      <th scope="row">{row.name}</th>
      <FigureCells figures={row.figures} />
    </tr>
  );

  const nothingToShow =
    years !== undefined && years.length === 0
      ? "No fiscal year yet. Add one on the Periods and lock screen."
      : report !== undefined && rows.length === 0
        ? "No income or expense accounts to budget."
        : undefined;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Budget against actual
        </h1>
        {years === undefined || years.length === 0 ? null : (
          <label className="page-head-field">
            Fiscal year
            <select
              value={yearId}
              disabled={busy}
              onChange={(event) => {
                setYearId(event.target.value);
                // The months typed and the report shown belong to the year they were asked for.
                setForm(undefined);
                setReport(undefined);
              }}
            >
              {years.map((year) => (
                <option key={year.fiscal_year_id} value={year.fiscal_year_id}>
                  {year.start} to {year.end}
                </option>
              ))}
            </select>
          </label>
        )}
        {report === undefined ? null : (
          <label className="page-head-field">
            Through
            <select value={report.through} disabled={busy} onChange={(event) => void load(yearId, event.target.value)}>
              {report.months.map((month) => (
                <option key={month} value={month}>
                  {month}
                </option>
              ))}
            </select>
          </label>
        )}
      </header>
      <p className="summary">A budget is held beside the books, never posted.</p>
      <Notices notice={notice} />

      {report === undefined ? null : (
        <dl className="stats" aria-label={`The result against the budget, through ${report.through}`}>
          <div className="stat">
            <dt>Budgeted result</dt>
            <dd>{report.result.budget}</dd>
          </div>
          <div className="stat">
            <dt>Actual result</dt>
            <dd>{report.result.actual}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Variance</dt>
            <dd>{report.result.variance}</dd>
          </div>
          <div className="stat">
            <dt>Verdict</dt>
            <dd className="stat-words">{VERDICTS[report.result.verdict].label}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="budget-accounts-title">
          <div className="pane-body">
            <h2 id="budget-accounts-title">
              Accounts <span className="count">{rows.length}</span>
            </h2>
            {nothingToShow === undefined ? null : <p className="pane-empty">{nothingToShow}</p>}
          </div>
          {report === undefined || rows.length === 0 ? null : (
            <table aria-labelledby="budget-accounts-title">
              <thead>
                <tr>
                  <th scope="col">Code</th>
                  <th scope="col">Account</th>
                  <th scope="col" className="amount">
                    Budget
                  </th>
                  <th scope="col" className="amount">
                    Actual
                  </th>
                  <th scope="col" className="amount">
                    Variance
                  </th>
                  <th scope="col" className="amount">
                    %
                  </th>
                  <th scope="col">Verdict</th>
                </tr>
              </thead>
              <tbody>
                {rows.filter((row) => row.income).map(accountRow)}
                <tr className="total-line">
                  <th scope="row" colSpan={2}>
                    Total income
                  </th>
                  <FigureCells figures={report.income} />
                </tr>
                {rows.filter((row) => !row.income).map(accountRow)}
                <tr className="total-line">
                  <th scope="row" colSpan={2}>
                    Total expenses
                  </th>
                  <FigureCells figures={report.expenses} />
                </tr>
                <tr className="total-line">
                  <th scope="row" colSpan={2}>
                    Result
                  </th>
                  <FigureCells figures={report.result} />
                </tr>
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The budget of the chosen account">
          {report === undefined || form === undefined || chosen === undefined ? (
            <p className="pane-empty">Choose an account.</p>
          ) : (
            <form className="pane-body" onSubmit={save} aria-labelledby="budget-form-title">
              <h2 id="budget-form-title">
                {chosen.code} {chosen.name}
                <span className="visually-hidden">, budget version</span> <span className="count">{report.version}</span>
              </h2>
              <div className="fields">
                {report.months.map((month, index) => (
                  <label key={month}>
                    {month}
                    <input
                      id={`budget-month-${index}`}
                      className="amount"
                      value={form.months[index] ?? ""}
                      onChange={(event) => editMonth(index, event.target.value)}
                      inputMode="decimal"
                      autoComplete="off"
                      aria-describedby="budget-months-hint"
                    />
                  </label>
                ))}
                <p id="budget-months-hint" className="hint">
                  Blank means nothing budgeted.
                </p>
              </div>
              <div className="actions">
                <button type="button" onClick={copyFirst}>
                  Copy first month to all
                </button>
                <button type="submit" className="primary" disabled={busy}>
                  Save as a new version
                </button>
              </div>
            </form>
          )}
        </aside>
      </div>
    </main>
  );
}
