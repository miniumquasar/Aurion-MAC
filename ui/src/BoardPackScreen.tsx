import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { FigureCells } from "./BudgetsScreen";
import { send } from "./channel";
import type { BoardCommentary } from "./generated/BoardCommentary";
import type { BoardPackView } from "./generated/BoardPackView";
import type { BoardSections } from "./generated/BoardSections";
import type { BudgetReportView } from "./generated/BudgetReportView";
import type { CashFlowReport } from "./generated/CashFlowReport";
import type { FiscalYearRecord } from "./generated/FiscalYearRecord";
import type { RatioReport } from "./generated/RatioReport";
import type { StatementReport } from "./generated/StatementReport";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { REFUSALS } from "./RatiosScreen";
import { CashFlowRows, StatementRows } from "./ThreeStatementScreen";

const SECTIONS: { key: keyof BoardSections; label: string }[] = [
  { key: "summary", label: "Summary" },
  { key: "trading", label: "Trading" },
  { key: "cash", label: "Cash" },
  { key: "risks", label: "Risks" },
  { key: "decisions", label: "Decisions needed" },
];

const BLANK: BoardSections = { summary: "", trading: "", cash: "", risks: "", decisions: "" };

// The month's commentary and figures, all read for the same month, or none.
type Pack = {
  view: BoardPackView;
  month: StatementReport;
  year: StatementReport;
  balance: StatementReport;
  cash: CashFlowReport;
  ratios: RatioReport;
  budget: BudgetReportView;
};

// The text typed, the commentary it started from, and the year and month it belongs to.
type Form = { key: string; base: BoardSections; sections: BoardSections };

const EMPTY_FORM: Form = { key: "", base: BLANK, sections: BLANK };

function formOf(view: BoardPackView): Form {
  const sections = view.current?.sections ?? BLANK;
  return { key: `${view.fiscal_year_id}:${view.month.label}`, base: sections, sections };
}

function changed(form: Form): boolean {
  return SECTIONS.some(({ key }) => form.sections[key] !== form.base[key]);
}

function statusText(commentary: BoardCommentary | null): string {
  return commentary === null ? "No commentary" : `${commentary.status === "final" ? "Final" : "Draft"}, version ${commentary.version}`;
}

function aboutText(commentary: BoardCommentary): string {
  return commentary.status === "final"
    ? `Version ${commentary.version}, marked final by ${commentary.saved_by} at ${commentary.saved_at}. Reason: ${commentary.reason ?? ""}`
    : `Version ${commentary.version}, draft, saved by ${commentary.saved_by} at ${commentary.saved_at}.`;
}

// The written sections, each line its own paragraph.
function CommentaryText({ sections }: { sections: BoardSections }) {
  const written = SECTIONS.filter(({ key }) => sections[key].trim() !== "");
  if (written.length === 0) {
    return <p className="pane-empty">No commentary for this month yet.</p>;
  }
  return (
    <>
      {written.flatMap(({ key, label }) => [
        <h3 key={`${key}-head`}>{label}</h3>,
        ...sections[key].split("\n").map((line, index) => <p key={`${key}-${index}`}>{line}</p>),
      ])}
    </>
  );
}

function StatementTable({ id, title, report }: { id: string; title: string; report: StatementReport }) {
  return (
    <>
      <h2 id={id}>{title}</h2>
      <table aria-labelledby={id}>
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
          <StatementRows report={report} />
        </tbody>
      </table>
    </>
  );
}

// The Board pack screen: one month's statements, ratios and budget against
// actual, with a commentary a person writes and versions. A save adds a draft
// version; marking a version final adds a final one. Nothing here posts, and
// every figure is the kernel's text.
export function BoardPackScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [years, setYears] = useState<FiscalYearRecord[] | undefined>(undefined);
  const [yearId, setYearId] = useState("");
  const [pack, setPack] = useState<Pack | undefined>(undefined);
  // The month the kernel answered whose figures were refused: its months stay to pick from.
  const [unread, setUnread] = useState<BoardPackView | undefined>(undefined);
  const [form, setForm] = useState<Form>(EMPTY_FORM);
  const [reason, setReason] = useState("");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the pack requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // The month on screen, read again when the screen is shown again; null lets the kernel choose.
  const shownMonth = useRef<string | null>(null);

  const load = useCallback(async (fiscalYearId: string, month: string | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "board_pack", args: { fiscal_year_id: fiscalYearId, month } }, "board_pack");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setPack(undefined);
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    const view = reply.value;
    const { from, to, label } = view.month;
    const [monthly, yearly, balance, cash, ratios, budget] = await Promise.all([
      send({ command: "profit_and_loss", args: { from, to } }, "statement"),
      send({ command: "profit_and_loss", args: { from: view.start, to } }, "statement"),
      send({ command: "balance_sheet", args: { as_at: to } }, "statement"),
      send({ command: "cash_flow_statement", args: { from, to } }, "cash_flow"),
      send({ command: "compute_ratios", args: { from, to } }, "ratio_report"),
      send({ command: "budget_against_actual", args: { fiscal_year_id: fiscalYearId, through: label } }, "budget_report"),
    ]);
    if (turn !== asked.current) {
      return;
    }
    // One refusal refuses the pack: figures of different dates would mislead.
    if (!monthly.ok || !yearly.ok || !balance.ok || !cash.ok || !ratios.ok || !budget.ok) {
      const failed = [monthly, yearly, balance, cash, ratios, budget].find((one) => !one.ok);
      setPack(undefined);
      setUnread(view);
      if (failed !== undefined && !failed.ok) {
        setNotice({ kind: "refused", code: failed.code, detail: failed.detail });
      }
      return;
    }
    shownMonth.current = label;
    setUnread(undefined);
    setPack({ view, month: monthly.value, year: yearly.value, balance: balance.value, cash: cash.value, ratios: ratios.value, budget: budget.value });
    // Unsaved text survives a reread of the same month, as when the screen is shown again.
    const next = formOf(view);
    setForm((typed) => (typed.key === next.key && changed(typed) ? { ...typed, base: next.base } : next));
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

  // On activation and on a change of year the pack is read; the kernel picks the month the first time.
  useEffect(() => {
    if (active && yearId !== "") {
      void load(yearId, shownMonth.current);
    }
  }, [active, yearId, load]);

  const guarded = async (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    // A write overtakes a month still being read, so its reply lands on the month it was for.
    asked.current += 1;
    setBusy(true);
    try {
      await work();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  // A save or a mark answers with the month's commentary; the figures stay as read.
  const apply = (view: BoardPackView) => {
    setPack((current) => (current === undefined ? current : { ...current, view }));
    setForm(formOf(view));
  };

  const view = pack?.view;
  const head = view ?? unread;
  const current = view?.current ?? null;
  const dirty = changed(form);

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (view === undefined) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        { command: "save_board_commentary", args: { fiscal_year_id: view.fiscal_year_id, month: view.month.label, sections: form.sections } },
        "board_pack",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const saved = reply.value.current?.version;
      setNotice({
        kind: "done",
        text: saved !== undefined && saved !== current?.version ? `Saved version ${saved}. Nothing is posted.` : "Nothing changed.",
      });
      apply(reply.value);
    });
  };

  const markFinal = () => {
    if (view === undefined || current === null) {
      return;
    }
    const { version } = current;
    void guarded(async () => {
      const reply = await send(
        { command: "mark_board_pack_final", args: { fiscal_year_id: view.fiscal_year_id, month: view.month.label, version, reason } },
        "board_pack",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        // What was shown may have changed since: read the month again.
        await load(view.fiscal_year_id, view.month.label);
        return;
      }
      setReason("");
      // Rows are insert-only: the final one is a new version, a copy of the one read.
      const marked = reply.value.final_version?.version ?? version;
      setNotice({ kind: "done", text: `Version ${version} is marked final as version ${marked}.` });
      apply(reply.value);
    });
  };

  const edit = (key: keyof BoardSections, text: string) =>
    setForm((typed) => ({ ...typed, sections: { ...typed.sections, [key]: text } }));

  const yearResult = pack?.year.lines.find((line) => line.cell.row_key === "result")?.display ?? "n/a";
  const finalVersion = view?.final_version ?? null;
  const olderFinal = finalVersion !== null && finalVersion.version !== current?.version ? finalVersion : null;
  const nothingToShow = years !== undefined && years.length === 0 ? "No fiscal year yet. Add one on the Periods and lock screen." : "No pack to show.";

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Board pack
        </h1>
        {years === undefined || years.length === 0 ? null : (
          <label className="page-head-field">
            Fiscal year
            <select
              value={yearId}
              disabled={busy}
              onChange={(event) => {
                // The pack, the month and the reason belong to the year they were read for.
                shownMonth.current = null;
                setPack(undefined);
                setUnread(undefined);
                setReason("");
                setYearId(event.target.value);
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
        {head === undefined ? null : (
          <label className="page-head-field">
            Month
            <select
              value={head.month.label}
              disabled={busy}
              onChange={(event) => {
                setReason("");
                void load(yearId, event.target.value);
              }}
            >
              {head.months.map((month) => (
                <option key={month.label} value={month.label}>
                  {month.label}
                </option>
              ))}
            </select>
          </label>
        )}
        {view === undefined ? null : (
          <>
            <button type="button" onClick={() => window.print()}>
              Print
            </button>
            <span className={current?.status === "final" ? "status status-pass" : "status status-pending"}>{statusText(current)}</span>
          </>
        )}
      </header>
      <p className="summary">One month's statements, ratios and commentary. Nothing here posts.</p>
      <Notices notice={notice} />

      {pack === undefined ? null : (
        <dl className="stats" aria-label={`The month ${pack.view.month.label} in figures`}>
          <div className="stat stat-key">
            <dt>Result for the month</dt>
            <dd>{pack.cash.result}</dd>
          </div>
          <div className="stat">
            <dt>Result year to date</dt>
            <dd>{yearResult}</dd>
          </div>
          <div className="stat">
            <dt>Closing cash</dt>
            <dd>{pack.cash.closing_cash}</dd>
          </div>
          <div className="stat">
            <dt>Commentary</dt>
            <dd className="stat-words">{statusText(current)}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-label="The board pack">
          {pack === undefined ? (
            <p className="pane-empty">{nothingToShow}</p>
          ) : (
            <div className="pane-body">
              <h2>
                Board pack {pack.view.month.label}: {pack.view.month.from} to {pack.view.month.to}
              </h2>

              <h2>Commentary</h2>
              {current === null ? null : <p className="hint">{aboutText(current)}</p>}
              <CommentaryText sections={current?.sections ?? BLANK} />

              <StatementTable id="board-month-title" title="Profit and loss for the month" report={pack.month} />
              <StatementTable
                id="board-year-title"
                title={`Profit and loss, year to date: ${pack.year.from} to ${pack.year.to}`}
                report={pack.year}
              />
              <StatementTable id="board-balance-title" title={`Balance sheet at ${pack.balance.to}`} report={pack.balance} />

              <h2 id="board-cash-title">
                Cash flow for the month{" "}
                <span className={pack.cash.check === "pass" ? "status status-pass" : "status status-fail"}>
                  {pack.cash.check === "pass" ? "Reconciles" : "Does not reconcile"}
                </span>
              </h2>
              <table aria-labelledby="board-cash-title">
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
                  <CashFlowRows cash={pack.cash} />
                </tbody>
              </table>

              <h2 id="board-ratios-title">Ratios for the month</h2>
              <table aria-labelledby="board-ratios-title">
                <thead>
                  <tr>
                    <th scope="col">Ratio</th>
                    <th scope="col" className="amount">
                      Value
                    </th>
                    <th scope="col">Working</th>
                  </tr>
                </thead>
                <tbody>
                  {pack.ratios.ratios.map((ratio) => (
                    <tr key={ratio.id}>
                      <th scope="row">{ratio.name}</th>
                      <td className="amount">{ratio.display ?? "n/a"}</td>
                      <td>
                        {ratio.outcome === "value"
                          ? (ratio.sentence ?? "")
                          : `Not computed. ${ratio.error === null ? "" : (REFUSALS[ratio.error] ?? ratio.error)}${ratio.classes.length > 0 ? ` ${ratio.classes.join(", ")}.` : ""}`}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>

              <h2 id="board-budget-title">Budget against actual, year to date through {pack.budget.through}</h2>
              {pack.budget.version > 0 ? (
                <table aria-labelledby="board-budget-title">
                  <thead>
                    <tr>
                      <th scope="col">Line</th>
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
                    <tr>
                      <th scope="row">Income</th>
                      <FigureCells figures={pack.budget.income} />
                    </tr>
                    <tr>
                      <th scope="row">Expenses</th>
                      <FigureCells figures={pack.budget.expenses} />
                    </tr>
                    <tr className="total-line">
                      <th scope="row">Result</th>
                      <FigureCells figures={pack.budget.result} />
                    </tr>
                  </tbody>
                </table>
              ) : (
                <p className="hint">No budget saved.</p>
              )}
            </div>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The commentary of the month">
          {pack === undefined ? (
            <p className="pane-empty">{nothingToShow}</p>
          ) : (
            <form className="pane-body" onSubmit={save} aria-labelledby="board-form-title">
              <h2 id="board-form-title">
                Commentary
                <span className="visually-hidden">, version</span> <span className="count">{current?.version ?? 0}</span>
              </h2>
              <div className="fields">
                {SECTIONS.map(({ key, label }) => (
                  <label key={key} className="wide">
                    {label}
                    <textarea value={form.sections[key]} onChange={(event) => edit(key, event.target.value)} rows={4} />
                  </label>
                ))}
              </div>
              <div className="actions">
                <button type="submit" className="primary" disabled={busy}>
                  Save as a new version
                </button>
              </div>
              <fieldset>
                <legend>Mark as final</legend>
                <div className="fields">
                  <label className="wide">
                    Reason
                    <textarea
                      value={reason}
                      onChange={(event) => setReason(event.target.value)}
                      rows={2}
                      aria-describedby={dirty ? "board-final-hint" : undefined}
                    />
                  </label>
                  {dirty ? (
                    <p id="board-final-hint" className="hint">
                      Save first.
                    </p>
                  ) : null}
                </div>
                <div className="actions">
                  <button
                    type="button"
                    onClick={markFinal}
                    disabled={busy || dirty || current === null || current.status === "final" || reason.trim() === ""}
                  >
                    Mark as final
                  </button>
                </div>
              </fieldset>
              {olderFinal === null ? null : (
                <details>
                  <summary>Final version {olderFinal.version}</summary>
                  <p className="hint">{aboutText(olderFinal)}</p>
                  <CommentaryText sections={olderFinal.sections} />
                </details>
              )}
            </form>
          )}
        </aside>
      </div>
    </main>
  );
}
