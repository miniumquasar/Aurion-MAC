import { useCallback, useEffect, useRef, useState } from "react";

import type { DrillProps, Screen, ScreenProps } from "./App";
import { send } from "./channel";
import type { SpendView } from "./generated/SpendView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Range = { from: string; to: string };

type Tab = "not_coded" | "missing" | "unusual";

const TABS: { tab: Tab; label: string; rule: string }[] = [
  { tab: "not_coded", label: "Not yet coded", rule: "Money-out bank lines no posting matches." },
  { tab: "missing", label: "Receipts missing", rule: "Bills and bank spends with no file attached." },
  {
    tab: "unusual",
    label: "Unusual",
    rule: "Over three times the account's median spend of the prior twelve months, from at least five.",
  },
];

type SpendProps = ScreenProps & DrillProps & { onNavigate: (screen: Screen) => void };

// The Spend review: bank lines paid out and not yet coded, bills and bank
// spends with no file, and spends far above the account's usual, over a range
// of dates. Every amount and count is the kernel's; the screen computes none.
// Nothing here is written: each button opens the screen that does the work.
export function SpendScreen({ active, titleId, onNavigate, onDrill }: SpendProps) {
  const [view, setView] = useState<SpendView | undefined>(undefined);
  const [typed, setTyped] = useState<Range>({ from: "", to: "" });
  const [tab, setTab] = useState<Tab>("not_coded");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // The range the kernel last answered with: coming back from a drill keeps it.
  const shown = useRef<Range | undefined>(undefined);

  const load = useCallback(async (from: string | null, to: string | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "spend_review", args: { from, to } }, "spend_review");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      // The review on screen stays: a refused range changed nothing.
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setNotice(NO_NOTICE);
    setView(reply.value);
    shown.current = { from: reply.value.from, to: reply.value.to };
    setTyped(shown.current);
  }, []);

  // The first activation lets the kernel pick the range, the month of today;
  // a later one reads the range on screen again.
  useEffect(() => {
    if (active) {
      void load(shown.current?.from ?? null, shown.current?.to ?? null);
    }
  }, [active, load]);

  const show = () => {
    // Two empty dates ask for the kernel's own range; one empty date is the kernel's to refuse.
    const blank = typed.from === "" && typed.to === "";
    void load(blank ? null : typed.from, blank ? null : typed.to);
  };

  const current = TABS.find((entry) => entry.tab === tab) ?? TABS[0];
  const listed =
    view === undefined ? 0 : tab === "not_coded" ? view.not_coded.length : tab === "missing" ? view.missing.length : view.unusual.length;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Spend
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
        <button type="button" className="primary" onClick={show}>
          Show
        </button>
      </header>
      <p className="summary">
        {view === undefined ? "" : `In ${view.currency}. `}Nothing here is written; each button opens the screen that does the
        work.
      </p>
      <Notices notice={notice} />
      <dl className="stats" aria-label={view === undefined ? "Spend" : `Spend of ${view.from} to ${view.to}`}>
        <div className="stat stat-key">
          <dt>Not yet coded</dt>
          <dd>{view === undefined ? "–" : String(view.not_coded_count)}</dd>
        </div>
        <div className="stat">
          <dt>Receipts missing</dt>
          <dd>{view === undefined ? "–" : String(view.missing_count)}</dd>
        </div>
        <div className="stat">
          <dt>Unusual</dt>
          <dd>{view === undefined ? "–" : String(view.unusual_count)}</dd>
        </div>
      </dl>

      <div className="workbench">
        <section className="pane" aria-labelledby="spend-list-title">
          <div className="tabs" role="tablist" aria-label="Spend lists">
            {TABS.map((entry) => (
              <button
                key={entry.tab}
                type="button"
                role="tab"
                className="tab"
                aria-selected={tab === entry.tab}
                onClick={() => setTab(entry.tab)}
              >
                {entry.label}
              </button>
            ))}
          </div>
          <div className="pane-body">
            <h2 id="spend-list-title">
              {current.label} <span className="count">{listed}</span>
            </h2>
            {view === undefined ? (
              <p className="pane-empty">Not read yet.</p>
            ) : listed === 0 ? (
              <p className="pane-empty">Nothing in this list for {view.from} to {view.to}.</p>
            ) : null}
          </div>
          {view === undefined || listed === 0 ? null : tab === "not_coded" ? (
            <table aria-labelledby="spend-list-title">
              <thead>
                <tr>
                  <th scope="col">Date</th>
                  <th scope="col">Bank</th>
                  <th scope="col">Description</th>
                  <th scope="col">Reference</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col">Go to</th>
                </tr>
              </thead>
              <tbody>
                {view.not_coded.map((line) => (
                  <tr key={line.line_id}>
                    <td>{line.date}</td>
                    <td>{line.bank}</td>
                    <th scope="row">{line.description}</th>
                    <td>{line.reference ?? ""}</td>
                    <td className="amount">{line.amount}</td>
                    <td>
                      <button
                        type="button"
                        id={`spend-not_coded-${line.line_id}`}
                        aria-label={`Code ${line.description}, ${line.date}`}
                        onClick={() => onNavigate("batch_coding")}
                      >
                        Code
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : tab === "missing" ? (
            <table aria-labelledby="spend-list-title">
              <thead>
                <tr>
                  <th scope="col">Date</th>
                  <th scope="col">Reference</th>
                  <th scope="col">Supplier</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col">Go to</th>
                </tr>
              </thead>
              <tbody>
                {view.missing.map((item) => (
                  <tr key={item.document_id}>
                    <td>{item.date}</td>
                    <th scope="row">{item.reference}</th>
                    <td>{item.counterparty ?? "–"}</td>
                    <td className="amount">{item.amount}</td>
                    <td>
                      <button
                        type="button"
                        id={`spend-missing-${item.document_id}`}
                        aria-label={`Attach a file to ${item.reference}`}
                        onClick={() => onNavigate("attachments")}
                      >
                        Attach
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          ) : (
            <table aria-labelledby="spend-list-title">
              <thead>
                <tr>
                  <th scope="col">Date</th>
                  <th scope="col">Reference</th>
                  <th scope="col">Account</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col" className="amount">
                    Median
                  </th>
                  <th scope="col" className="amount">
                    Earlier
                  </th>
                  <th scope="col">Go to</th>
                </tr>
              </thead>
              <tbody>
                {view.unusual.map((item) => {
                  const key = `${item.document_id}-${item.account_id}`;
                  const buttonId = `spend-unusual-${key}`;
                  return (
                    <tr key={key}>
                      <td>{item.date}</td>
                      <th scope="row">{item.reference}</th>
                      <td>{item.account}</td>
                      <td className="amount">{item.amount}</td>
                      <td className="amount">{item.median}</td>
                      <td className="amount">{String(item.earlier)}</td>
                      <td>
                        <button
                          type="button"
                          id={buttonId}
                          aria-label={`Postings of ${item.reference}, ${item.account}`}
                          onClick={() =>
                            onDrill({
                              target: { target: "document", value: { document_id: item.document_id } },
                              title: `Postings of ${item.reference}`,
                              back: "spend",
                              backFocusId: buttonId,
                            })
                          }
                        >
                          Postings
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-labelledby="spend-rule-title">
          <div className="pane-body">
            <h2 id="spend-rule-title">How this list is made</h2>
            <p>{current.rule}</p>
          </div>
        </aside>
      </div>
    </main>
  );
}
