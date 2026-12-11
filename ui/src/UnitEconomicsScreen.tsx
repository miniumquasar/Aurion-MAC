import { useCallback, useEffect, useRef, useState } from "react";

import type { Screen, ScreenProps } from "./App";
import { send } from "./channel";
import type { UnitEconomicsView } from "./generated/UnitEconomicsView";
import type { UnitRow } from "./generated/UnitRow";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Range = { from: string; to: string };

// The request the kernel last answered: a later activation or a change of category reads it again.
type Shown = Range & { category: string | null };

type UnitEconomicsProps = ScreenProps & { onNavigate: (screen: Screen) => void };

// The figures of one row after its name, every one the kernel's text.
function RowCells({ row }: { row: UnitRow }) {
  return (
    <>
      <td className="amount">{row.revenue}</td>
      <td className="amount">{row.cost_of_sales}</td>
      <td className="amount">{row.gross_margin}</td>
      <td className="amount">{row.gross_margin_percent ?? "n/a"}</td>
      <td className="amount">{row.other_direct}</td>
      <td className="amount">{row.contribution}</td>
      <td className="amount">{row.contribution_percent ?? "n/a"}</td>
    </>
  );
}

// The Unit economics screen: revenue, cost of sales, gross margin, other direct
// expenses and contribution for each value of one tracking category, with what
// no line carries as Not tagged and the profit and loss as Total. Every amount
// and percent is the kernel's; the screen computes none. Nothing is written.
export function UnitEconomicsScreen({ active, titleId, onNavigate }: UnitEconomicsProps) {
  const [view, setView] = useState<UnitEconomicsView | undefined>(undefined);
  const [typed, setTyped] = useState<Range>({ from: "", to: "" });
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // The kernel answers NotFound to a request without dates only when the book has no fiscal year.
  const [noYear, setNoYear] = useState(false);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  const shown = useRef<Shown | undefined>(undefined);

  const load = useCallback(async (from: string | null, to: string | null, category: string | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "unit_economics", args: { from, to, category_id: category } }, "unit_economics");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok && reply.code === "NotFound" && from === null && to === null && category === null) {
      setNoYear(true);
      setNotice(NO_NOTICE);
      return;
    }
    if (!reply.ok) {
      // The figures on screen stay: a refused range or category changed nothing.
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setNotice(NO_NOTICE);
    setNoYear(false);
    setView(reply.value);
    shown.current = { from: reply.value.from, to: reply.value.to, category: reply.value.category_id };
    setTyped({ from: reply.value.from, to: reply.value.to });
  }, []);

  // The first activation lets the kernel pick the range and the category; a later one reads them again.
  useEffect(() => {
    if (active) {
      void load(shown.current?.from ?? null, shown.current?.to ?? null, shown.current?.category ?? null);
    }
  }, [active, load]);

  // A change of category reads the typed range too, so the typed dates are never silently replaced.
  const show = (category = shown.current?.category ?? null) => {
    // Two empty dates ask for the kernel's own range; one empty date is the kernel's to refuse.
    const blank = typed.from === "" && typed.to === "";
    void load(blank ? null : typed.from, blank ? null : typed.to, category);
  };

  const categories = view?.categories ?? [];
  const category = categories.find((choice) => choice.category_id === view?.category_id);
  const percent = (value: string | null, after: string) => (view === undefined ? "–" : value === null ? "n/a" : `${value}${after}`);

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Unit economics
        </h1>
        <label className="page-head-field">
          From
          <input
            value={typed.from}
            onChange={(event) => setTyped((range) => ({ ...range, from: event.target.value }))}
            placeholder="YYYY-MM-DD"
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
        <label className="page-head-field">
          To
          <input
            value={typed.to}
            onChange={(event) => setTyped((range) => ({ ...range, to: event.target.value }))}
            placeholder="YYYY-MM-DD"
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
        <label className="page-head-field">
          Category
          <select
            value={view?.category_id ?? ""}
            disabled={categories.length === 0}
            onChange={(event) => show(event.target.value)}
          >
            {categories.length === 0 ? <option value="">None</option> : null}
            {categories.map((choice) => (
              <option key={choice.category_id} value={choice.category_id}>
                {choice.name}
              </option>
            ))}
          </select>
        </label>
        <button type="button" className="primary" onClick={() => show()}>
          Show
        </button>
      </header>
      <p className="summary">
        {view === undefined ? "" : `In ${view.currency}. `}Only accounts of the classes revenue, cost of sales and operating
        expenses count. Not tagged is the posted total less tagged lines. Nothing is written.
      </p>
      <Notices notice={notice} />
      <dl className="stats" aria-label={view === undefined ? "Unit economics" : `Unit economics of ${view.from} to ${view.to}`}>
        <div className="stat stat-key">
          <dt>Revenue</dt>
          <dd>{view === undefined ? "–" : view.total.revenue}</dd>
        </div>
        <div className="stat">
          <dt>Gross margin</dt>
          <dd>{percent(view?.total.gross_margin_percent ?? null, "%")}</dd>
        </div>
        <div className="stat">
          <dt>Contribution</dt>
          <dd>{percent(view?.total.contribution_percent ?? null, "%")}</dd>
        </div>
        <div className="stat">
          <dt>Not tagged</dt>
          <dd>{percent(view?.not_tagged_share ?? null, "% of revenue")}</dd>
        </div>
      </dl>

      <section className="pane" aria-labelledby="unit-economics-title">
        <div className="pane-body">
          <h2 id="unit-economics-title">
            {category === undefined ? "All lines" : `By ${category.name}`} <span className="count">{view?.rows.length ?? 0}</span>
          </h2>
          {noYear ? <p className="pane-empty">No fiscal year yet. Add one on the Periods and lock screen.</p> : null}
          {view !== undefined && categories.length === 0 ? (
            <>
              <p className="pane-empty">No tracking category yet, so everything is Not tagged.</p>
              <div className="actions">
                <button type="button" onClick={() => onNavigate("tracking")}>
                  Open Tracking
                </button>
              </div>
            </>
          ) : null}
        </div>
        {view === undefined ? null : (
          <table aria-labelledby="unit-economics-title">
            <thead>
              <tr>
                <th scope="col">Value</th>
                <th scope="col" className="amount">
                  Revenue
                </th>
                <th scope="col" className="amount">
                  Cost of sales
                </th>
                <th scope="col" className="amount">
                  Gross margin
                </th>
                <th scope="col" className="amount">
                  Gross margin %
                </th>
                <th scope="col" className="amount">
                  Other direct expenses
                </th>
                <th scope="col" className="amount">
                  Contribution
                </th>
                <th scope="col" className="amount">
                  Contribution %
                </th>
              </tr>
            </thead>
            <tbody>
              {view.rows.map((row) => (
                <tr key={row.value_id ?? row.name}>
                  <th scope="row">{row.name}</th>
                  <RowCells row={row} />
                </tr>
              ))}
              <tr key="not_tagged" className="total-line">
                <th scope="row">{view.not_tagged.name}</th>
                <RowCells row={view.not_tagged} />
              </tr>
              <tr key="total" className="total-line">
                <th scope="row">{view.total.name}</th>
                <RowCells row={view.total} />
              </tr>
            </tbody>
          </table>
        )}
      </section>
    </main>
  );
}
