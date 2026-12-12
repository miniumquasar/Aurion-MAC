import { useCallback, useEffect, useRef, useState } from "react";

import type { Screen, ScreenProps } from "./App";
import { send } from "./channel";
import type { BridgeView } from "./generated/BridgeView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Dates = Pick<BridgeView, "base_from" | "base_to" | "current_from" | "current_to">;

const DATE_FIELDS: [keyof Dates, string][] = [
  ["base_from", "Base from"],
  ["base_to", "Base to"],
  ["current_from", "Current from"],
  ["current_to", "Current to"],
];

const NO_DATES: Dates = { base_from: "", base_to: "", current_from: "", current_to: "" };

// The request the kernel last answered: a later activation or a change of category reads it again.
type Shown = { dates: Dates; category: string | null };

type BridgesProps = ScreenProps & { onNavigate: (screen: Screen) => void };

// The Bridges screen: base revenue to current revenue in seven steps (volume,
// mix, price, new, lost, no quantity, rounding) over the values of one
// tracking category. Every amount, quantity and price is the kernel's; the
// screen computes none. Nothing is written.
export function BridgesScreen({ active, titleId, onNavigate }: BridgesProps) {
  const [view, setView] = useState<BridgeView | undefined>(undefined);
  const [typed, setTyped] = useState<Dates>(NO_DATES);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // The kernel answers NotFound to a request without dates only when the book has no fiscal year.
  const [noYear, setNoYear] = useState(false);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  const shown = useRef<Shown | undefined>(undefined);

  const load = useCallback(async (dates: Dates | null, category: string | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send(
      {
        command: "revenue_bridge",
        args: {
          base_from: dates?.base_from ?? null,
          base_to: dates?.base_to ?? null,
          current_from: dates?.current_from ?? null,
          current_to: dates?.current_to ?? null,
          category_id: category,
        },
      },
      "revenue_bridge",
    );
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok && reply.code === "NotFound" && dates === null && category === null) {
      setNoYear(true);
      setNotice(NO_NOTICE);
      return;
    }
    if (!reply.ok) {
      // The figures on screen stay: a refused range or category changed nothing.
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    const { base_from, base_to, current_from, current_to, category_id } = reply.value;
    const answered = { base_from, base_to, current_from, current_to };
    setNotice(NO_NOTICE);
    setNoYear(false);
    setView(reply.value);
    shown.current = { dates: answered, category: category_id };
    setTyped(answered);
  }, []);

  // The first activation lets the kernel pick the ranges and the category; a later one reads them again.
  useEffect(() => {
    if (active) {
      const last = shown.current;
      void load(last?.dates ?? null, last?.category ?? null);
    }
  }, [active, load]);

  // Any request reads the typed dates too, so they are never silently replaced.
  const show = (category = shown.current?.category ?? null) => {
    // Four empty dates ask for the kernel's own ranges; some empty dates are the kernel's to refuse.
    const blank = DATE_FIELDS.every(([field]) => typed[field] === "");
    void load(blank ? null : typed, category);
  };

  const categories = view?.categories ?? [];
  const category = categories.find((choice) => choice.category_id === view?.category_id);

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Bridges
        </h1>
        {DATE_FIELDS.map(([field, label]) => (
          <label key={field} className="page-head-field">
            {label}
            <input
              value={typed[field]}
              onChange={(event) => setTyped((dates) => ({ ...dates, [field]: event.target.value }))}
              placeholder="YYYY-MM-DD"
              autoComplete="off"
              inputMode="numeric"
            />
          </label>
        ))}
        <label className="page-head-field">
          Category
          <select value={view?.category_id ?? ""} disabled={categories.length === 0} onChange={(event) => show(event.target.value)}>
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
        {view === undefined ? "" : `In ${view.currency}. `}Tagged lines on revenue accounts. A product is sold in a period when
        its quantity there is above zero. Nothing is written.
      </p>
      <Notices notice={notice} />
      <dl
        className="stats"
        aria-label={
          view === undefined
            ? "Revenue bridge"
            : `Revenue bridge from ${view.base_from} to ${view.base_to} against ${view.current_from} to ${view.current_to}`
        }
      >
        <div className="stat">
          <dt>Base revenue</dt>
          <dd>{view === undefined ? "–" : view.base_revenue}</dd>
        </div>
        <div className="stat">
          <dt>Current revenue</dt>
          <dd>{view === undefined ? "–" : view.current_revenue}</dd>
        </div>
        <div className="stat stat-key">
          <dt>Movement</dt>
          <dd>{view === undefined ? "–" : view.movement}</dd>
        </div>
      </dl>

      {/* Each table has its own full-width pane: the product table is seven columns wide. */}
      <section className="pane" aria-labelledby="bridges-steps-title">
        <div className="pane-body">
          <h2 id="bridges-steps-title">Bridge</h2>
          {noYear ? <p className="pane-empty">No fiscal year yet. Add one on the Periods and lock screen.</p> : null}
          {view !== undefined && categories.length === 0 ? (
            <>
              <p className="pane-empty">No tracking category yet, so no line carries a product.</p>
              <div className="actions">
                <button type="button" onClick={() => onNavigate("tracking")}>
                  Open Tracking
                </button>
              </div>
            </>
          ) : null}
        </div>
        {view === undefined ? null : (
          <table aria-labelledby="bridges-steps-title">
            <thead>
              <tr>
                <th scope="col">Step</th>
                <th scope="col" className="amount">
                  Amount
                </th>
                <th scope="col">How</th>
              </tr>
            </thead>
            <tbody>
              <tr key="base" className="total-line">
                <th scope="row">Base revenue</th>
                <td className="amount">{view.base_revenue}</td>
                <td />
              </tr>
              {view.rows.map((row) => (
                <tr key={row.key}>
                  <th scope="row">{row.name}</th>
                  <td className="amount">{row.amount}</td>
                  <td>{row.formula}</td>
                </tr>
              ))}
              <tr key="current" className="total-line">
                <th scope="row">Current revenue</th>
                <td className="amount">{view.current_revenue}</td>
                <td />
              </tr>
            </tbody>
          </table>
        )}
      </section>

      <section className="pane" aria-labelledby="bridges-options-title">
        <div className="pane-body">
          <h2 id="bridges-options-title">
            {category === undefined ? "Products" : `By ${category.name}`} <span className="count">{view?.options.length ?? 0}</span>
          </h2>
        </div>
        {view === undefined || view.options.length === 0 ? null : (
          <table aria-labelledby="bridges-options-title">
            <thead>
              <tr>
                <th scope="col">Product</th>
                <th scope="col" className="amount">
                  Base quantity
                </th>
                <th scope="col" className="amount">
                  Base price
                </th>
                <th scope="col" className="amount">
                  Base revenue
                </th>
                <th scope="col" className="amount">
                  Current quantity
                </th>
                <th scope="col" className="amount">
                  Current price
                </th>
                <th scope="col" className="amount">
                  Current revenue
                </th>
              </tr>
            </thead>
            <tbody>
              {view.options.map((option) => (
                <tr key={option.value_id}>
                  <th scope="row">{option.name}</th>
                  <td className="amount">{option.base_quantity}</td>
                  <td className="amount">{option.base_price ?? "n/a"}</td>
                  <td className="amount">{option.base_revenue}</td>
                  <td className="amount">{option.current_quantity}</td>
                  <td className="amount">{option.current_price ?? "n/a"}</td>
                  <td className="amount">{option.current_revenue}</td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>
    </main>
  );
}
