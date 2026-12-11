import { useCallback, useEffect, useRef, useState } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { MarketRiskView } from "./generated/MarketRiskView";
import type { RateBasis } from "./generated/RateBasis";
import type { RateLine } from "./generated/RateLine";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The Market risk screen: each Treasury facility marked fixed or floating, and
// the kernel's yearly cost of a rate shock on the floating ones in use. A basis
// change saves a new version of the map. Nothing here posts or drafts; every
// amount is the kernel's text and the screen computes none.
export function MarketRiskScreen({ active, titleId }: ScreenProps) {
  const [asAt, setAsAt] = useState(today);
  const [shock, setShock] = useState("100");
  // Undefined until the kernel has answered for the date and shock.
  const [view, setView] = useState<MarketRiskView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const load = useCallback(async (date: string, shockBp: string) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "market_risk", args: { as_at: date, shock_bp: shockBp } }, "market_risk");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setView(undefined);
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setView(reply.value);
  }, []);

  // Read on activation and on each whole date with a shock; a date still being typed is not asked for.
  const whole = asAt.trim().length === "YYYY-MM-DD".length;
  const ready = whole && shock.trim() !== "";
  useEffect(() => {
    if (active && ready) {
      void load(asAt.trim(), shock.trim());
    }
  }, [active, ready, asAt, shock, load]);

  const setBasis = async (line: RateLine, basis: RateBasis) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const before = view?.basis_version;
      const reply = await send({ command: "save_rate_basis", args: { facility_id: line.facility_id, basis } }, "rate_basis_saved");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the current map writes nothing: the kernel answers with that version.
      setNotice({
        kind: "done",
        text: reply.value.version === before ? "Nothing changed." : `Saved basis version ${reply.value.version}. Nothing is posted.`,
      });
      if (ready) {
        await load(asAt.trim(), shock.trim());
      }
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const facilities = view?.facilities ?? [];

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Market risk
        </h1>
        <label className="page-head-field">
          As at
          <input
            value={asAt}
            disabled={busy}
            onChange={(event) => {
              setAsAt(event.target.value);
              // A refusal belongs to the date it was for.
              setNotice(NO_NOTICE);
            }}
            placeholder="YYYY-MM-DD"
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
        <label className="page-head-field">
          Rate shock (basis points)
          <input
            className="amount"
            value={shock}
            disabled={busy}
            onChange={(event) => {
              setShock(event.target.value);
              setNotice(NO_NOTICE);
            }}
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
      </header>
      <p className="summary">Shocks are yours; no rate is fetched, nothing is posted. Drawn is as typed under Treasury.</p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label={`Rate exposure as at ${view.as_at}, in ${view.currency}`}>
          <div className="stat">
            <dt>Floating drawn</dt>
            <dd>{view.floating_drawn}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Yearly cost, rates up {view.shock_bp} bp</dt>
            <dd>{view.up}</dd>
          </div>
          <div className="stat">
            <dt>Yearly cost, rates down</dt>
            <dd>{view.down}</dd>
          </div>
          <div className="stat">
            <dt>Not marked</dt>
            <dd>{view.unmarked}</dd>
          </div>
          <div className="stat">
            <dt>Currency exposure</dt>
            <dd className="stat-words">None: single-currency</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="rates-title">
          <div className="pane-body">
            <h2 id="rates-title">
              Interest rates <span className="count">{facilities.length}</span>
            </h2>
            {view !== undefined && facilities.length === 0 ? <p className="pane-empty">No facilities yet. Record them on the Treasury screen.</p> : null}
            {view === undefined || facilities.length === 0 ? null : (
              <p className="hint">Basis version {view.basis_version}. Mark each facility; only floating ones in use are shocked.</p>
            )}
          </div>
          {view === undefined || facilities.length === 0 ? null : (
            <table aria-labelledby="rates-title">
              <thead>
                <tr>
                  <th scope="col">Facility</th>
                  <th scope="col">Lender</th>
                  <th scope="col">Basis</th>
                  <th scope="col" className="amount">
                    Drawn
                  </th>
                  <th scope="col" className="amount">
                    Rate %
                  </th>
                  <th scope="col" className="amount">
                    If rates rise
                  </th>
                  <th scope="col" className="amount">
                    If rates fall
                  </th>
                </tr>
              </thead>
              <tbody>
                {facilities.map((line) => (
                  <tr key={line.facility_id}>
                    <th scope="row">{line.name}</th>
                    <td>{line.lender}</td>
                    <td>
                      <select
                        value={line.basis ?? ""}
                        disabled={busy || !ready}
                        onChange={(event) => void setBasis(line, event.target.value === "floating" ? "floating" : "fixed")}
                        aria-label={`Rate basis of ${line.name}`}
                      >
                        <option value="" disabled>
                          Not marked
                        </option>
                        <option value="fixed">Fixed</option>
                        <option value="floating">Floating</option>
                      </select>
                    </td>
                    <td className="amount">{line.drawn}</td>
                    <td className="amount">{line.interest_rate}</td>
                    <td className="amount">{line.up ?? "n/a"}</td>
                    <td className="amount">{line.down ?? "n/a"}</td>
                  </tr>
                ))}
                <tr className="total-line">
                  <th scope="row" colSpan={3}>
                    Floating and in use
                  </th>
                  <td className="amount">{view.floating_drawn}</td>
                  <td />
                  <td className="amount">{view.up}</td>
                  <td className="amount">{view.down}</td>
                </tr>
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-labelledby="currency-title">
          <div className="pane-body">
            <h2 id="currency-title">Currency</h2>
            {view === undefined ? null : <p className="pane-empty">{view.currency_note}</p>}
          </div>
        </aside>
      </div>
    </main>
  );
}
