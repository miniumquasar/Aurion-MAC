import { useCallback, useEffect, useRef, useState } from "react";

import type { Screen, ScreenProps } from "./App";
import { send } from "./channel";
import type { PricingRow } from "./generated/PricingRow";
import type { PricingView } from "./generated/PricingView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Range = { from: string; to: string };

// The request the kernel last answered: a later activation, a change of category or a chosen product reads it again.
type Shown = Range & { category: string | null; value: string | null };

type PricingProps = ScreenProps & { onNavigate: (screen: Screen) => void };

// Revenue, quantity, no quantity and average price of one row, every one the kernel's text.
function SalesCells({ row }: { row: PricingRow }) {
  return (
    <>
      <td className="amount">{row.revenue}</td>
      <td className="amount">{row.quantity}</td>
      <td className="amount">{row.no_quantity}</td>
      <td className="amount">{row.average_price ?? "n/a"}</td>
    </>
  );
}

// The margin figures of a product row or the total.
function MarginCells({ row }: { row: PricingRow }) {
  return (
    <>
      <td className="amount">{row.cost_of_sales ?? "n/a"}</td>
      <td className="amount">{row.margin ?? "n/a"}</td>
      <td className="amount">{row.margin_per_unit ?? "n/a"}</td>
    </>
  );
}

// The Pricing and margins screen: revenue, quantity, average price, cost of
// sales and margin for each value of one tracking category, and the customers
// of the chosen value. Every amount, price and percent is the kernel's; the
// screen computes none. Nothing is written.
export function PricingScreen({ active, titleId, onNavigate }: PricingProps) {
  const [view, setView] = useState<PricingView | undefined>(undefined);
  const [typed, setTyped] = useState<Range>({ from: "", to: "" });
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // The kernel answers NotFound to a request without dates only when the book has no fiscal year.
  const [noYear, setNoYear] = useState(false);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  const shown = useRef<Shown | undefined>(undefined);

  const load = useCallback(async (from: string | null, to: string | null, category: string | null, value: string | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send(
      { command: "pricing_margins", args: { from, to, category_id: category, value_id: value } },
      "pricing_margins",
    );
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok && reply.code === "NotFound" && from === null && to === null && category === null && value === null) {
      setNoYear(true);
      setNotice(NO_NOTICE);
      return;
    }
    if (!reply.ok) {
      // The figures on screen stay: a refused range, category or product changed nothing.
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setNotice(NO_NOTICE);
    setNoYear(false);
    setView(reply.value);
    shown.current = { from: reply.value.from, to: reply.value.to, category: reply.value.category_id, value: reply.value.value_id };
    setTyped({ from: reply.value.from, to: reply.value.to });
  }, []);

  // The first activation lets the kernel pick the range and the category; a later one reads them again.
  useEffect(() => {
    if (active) {
      const last = shown.current;
      void load(last?.from ?? null, last?.to ?? null, last?.category ?? null, last?.value ?? null);
    }
  }, [active, load]);

  // Any request reads the typed range too, so the typed dates are never silently replaced.
  const show = (category = shown.current?.category ?? null, value = shown.current?.value ?? null) => {
    // Two empty dates ask for the kernel's own range; one empty date is the kernel's to refuse.
    const blank = typed.from === "" && typed.to === "";
    void load(blank ? null : typed.from, blank ? null : typed.to, category, value);
  };

  const categories = view?.categories ?? [];
  const category = categories.find((choice) => choice.category_id === view?.category_id);
  const product = view?.rows.find((row) => row.key !== null && row.key === view.value_id);
  const percent = (value: string | null) => (view === undefined ? "–" : value === null ? "n/a" : `${value}%`);

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Pricing and margins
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
            onChange={(event) => show(event.target.value, null)}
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
        {view === undefined ? "" : `In ${view.currency}. `}Tagged lines on revenue and cost of sales accounts. Average price
        uses only revenue with a quantity; the rest is No quantity. Nothing is written.
      </p>
      <Notices notice={notice} />
      <dl className="stats" aria-label={view === undefined ? "Pricing and margins" : `Pricing and margins of ${view.from} to ${view.to}`}>
        <div className="stat stat-key">
          <dt>Revenue</dt>
          <dd>{view === undefined ? "–" : view.total.revenue}</dd>
        </div>
        <div className="stat">
          <dt>Quantity covered</dt>
          <dd>{percent(view?.covered_share ?? null)}</dd>
        </div>
        <div className="stat">
          <dt>Average margin</dt>
          <dd>{percent(view?.margin_percent ?? null)}</dd>
        </div>
      </dl>

      <div className="workbench">
        <section className="pane" aria-labelledby="pricing-products-title">
          <div className="pane-body">
            <h2 id="pricing-products-title">
              {category === undefined ? "Products" : `By ${category.name}`} <span className="count">{view?.rows.length ?? 0}</span>
            </h2>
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
            <table aria-labelledby="pricing-products-title">
              <thead>
                <tr>
                  <th scope="col">Product</th>
                  <th scope="col" className="amount">
                    Revenue
                  </th>
                  <th scope="col" className="amount">
                    Quantity
                  </th>
                  <th scope="col" className="amount">
                    No quantity
                  </th>
                  <th scope="col" className="amount">
                    Average price
                  </th>
                  <th scope="col" className="amount">
                    Cost of sales
                  </th>
                  <th scope="col" className="amount">
                    Margin
                  </th>
                  <th scope="col" className="amount">
                    Margin per unit
                  </th>
                </tr>
              </thead>
              <tbody>
                {view.rows.map((row) => (
                  <tr
                    key={row.key ?? row.name}
                    tabIndex={0}
                    className={row.key === view.value_id ? "row-action row-current" : "row-action"}
                    aria-label={`${row.name}: revenue ${row.revenue}, quantity ${row.quantity}. Press Enter to list its customers.`}
                    onClick={() => show(view.category_id, row.key)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        show(view.category_id, row.key);
                      }
                    }}
                  >
                    <th scope="row">{row.name}</th>
                    <SalesCells row={row} />
                    <MarginCells row={row} />
                  </tr>
                ))}
                <tr key="total" className="total-line">
                  <th scope="row">{view.total.name}</th>
                  <SalesCells row={view.total} />
                  <MarginCells row={view.total} />
                </tr>
              </tbody>
            </table>
          )}
        </section>

        <section className="pane" aria-labelledby="pricing-customers-title">
          <div className="pane-body">
            <h2 id="pricing-customers-title">{product === undefined ? "Customers" : `Customers of ${product.name}`}</h2>
            {product === undefined ? <p className="pane-empty">Choose a product.</p> : null}
            {product !== undefined && view?.customers.length === 0 ? (
              <p className="pane-empty">No sales of {product.name} in this range.</p>
            ) : null}
          </div>
          {product === undefined || view === undefined || view.customers.length === 0 ? null : (
            <table aria-labelledby="pricing-customers-title">
              <thead>
                <tr>
                  <th scope="col">Customer</th>
                  <th scope="col" className="amount">
                    Revenue
                  </th>
                  <th scope="col" className="amount">
                    Quantity
                  </th>
                  <th scope="col" className="amount">
                    No quantity
                  </th>
                  <th scope="col" className="amount">
                    Average price
                  </th>
                </tr>
              </thead>
              <tbody>
                {view.customers.map((row) => (
                  <tr key={row.key ?? "no_customer"}>
                    <th scope="row">{row.name}</th>
                    <SalesCells row={row} />
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>
      </div>
    </main>
  );
}
