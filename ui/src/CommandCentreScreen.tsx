import { useEffect, useState } from "react";

import type { Screen, ScreenProps } from "./App";
import { send } from "./channel";
import { ITEM_NAMES } from "./CloseScreen";
import type { CommandCentreView } from "./generated/CommandCentreView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type CommandCentreProps = ScreenProps & { onNavigate: (screen: Screen) => void };

// The Command centre: cash, the result, close progress and the work that waits
// for a person, read from the books in one call. Every figure and count is the
// kernel's; the screen computes none of them. Nothing here posts, approves or
// changes anything: each button opens the screen where a person does the work.
export function CommandCentreScreen({ active, titleId, onNavigate }: CommandCentreProps) {
  const [view, setView] = useState<CommandCentreView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);

  useEffect(() => {
    if (!active) {
      return;
    }
    void (async () => {
      const reply = await send({ command: "command_centre", args: {} }, "command_centre");
      if (!reply.ok) {
        setView(undefined);
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice(NO_NOTICE);
      setView(reply.value);
    })();
  }, [active]);

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Command centre
        </h1>
        {view === undefined ? (
          <span className="status status-pending">Not read</span>
        ) : (
          <span className="status status-pass">As at {view.today}</span>
        )}
      </header>
      <p className="summary">
        Read from the books as they stand{view === undefined ? "" : `, in ${view.currency}`}. Nothing here posts, approves or changes
        anything; each button opens the screen where a person does the work.
      </p>
      <Notices notice={notice} />
      <dl className="stats">
        <div className="stat stat-key">
          <dt>Cash</dt>
          <dd>{view?.cash ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Result this month</dt>
          <dd>{view?.month_result ?? "–"}</dd>
        </div>
        {view !== undefined && view.year_from === null ? (
          <div className="stat">
            <dt>Result this year</dt>
            <dd className="stat-words">No fiscal year</dd>
          </div>
        ) : (
          <div className="stat">
            <dt>{view === undefined ? "Result this year" : `Result since ${view.year_from}`}</dt>
            <dd>{view?.year_result ?? "–"}</dd>
          </div>
        )}
        <div className="stat">
          <dt>{view === undefined ? "Close checks" : `Close checks ${view.close_month}`}</dt>
          <dd>{view === undefined ? "–" : `${view.checks_passed} of ${view.checks_total} pass`}</dd>
        </div>
      </dl>
      <div className="workbench">
        <section className="pane" aria-labelledby="centre-waiting-title">
          <div className="pane-body">
            <h2 id="centre-waiting-title">Needs a person</h2>
            {view === undefined ? <p className="pane-empty">Not read yet.</p> : null}
          </div>
          {view === undefined ? null : (
            <table aria-labelledby="centre-waiting-title">
              <thead>
                <tr>
                  <th scope="col">Work</th>
                  <th scope="col" className="amount">
                    Waiting
                  </th>
                  <th scope="col">Go to</th>
                </tr>
              </thead>
              <tbody>
                {view.waiting.map((row) => (
                  <tr key={row.id}>
                    <th scope="row">{row.label}</th>
                    <td className="amount">{String(row.count)}</td>
                    <td>
                      <button
                        type="button"
                        id={`centre-open-${row.id}`}
                        aria-label={`Open: ${row.label}`}
                        onClick={() => onNavigate(row.screen)}
                      >
                        Open
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>
        <aside className="pane pane-detail" aria-labelledby="centre-failing-title">
          <div className="pane-body">
            <h2 id="centre-failing-title">
              Failing close checks <span className="count">{view === undefined ? "–" : view.failing.length}</span>
            </h2>
            {view === undefined ? (
              <p className="pane-empty">Not read yet.</p>
            ) : view.failing.length === 0 ? (
              <p className="pane-empty">No check fails in {view.close_month}.</p>
            ) : (
              <ul className="checklist" aria-labelledby="centre-failing-title">
                {view.failing.map((id) => (
                  <li key={id}>{ITEM_NAMES[id] ?? id}</li>
                ))}
              </ul>
            )}
            {view === undefined ? null : <p className="hint">{view.checks_review} listed for review.</p>}
            <button type="button" id="centre-open-close" onClick={() => onNavigate("close")}>
              Open the close
            </button>
          </div>
        </aside>
      </div>
    </main>
  );
}
