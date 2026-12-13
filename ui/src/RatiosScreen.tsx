import { useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { ActivityStats } from "./generated/ActivityStats";
import type { RatioReport } from "./generated/RatioReport";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

export const REFUSALS: Record<string, string> = {
  MissingClass: "No account carries",
  ZeroDenominator: "The denominator is zero, so there is no value.",
};

// The Ratios screen: the v1 ratios of a period, each with the arithmetic in words, the accounts
// the figures come from and, when a ratio cannot be computed, the reason with the classes that
// have no account. Nothing here changes the books. The activity counts of the period and the
// button that rebuilds the read models sit below.
export function RatiosScreen({ active, titleId }: ScreenProps) {
  const [from, setFrom] = useState(`${today().slice(0, 7)}-01`);
  const [to, setTo] = useState(today());
  const [report, setReport] = useState<RatioReport | undefined>(undefined);
  const [activity, setActivity] = useState<ActivityStats | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const inFlight = useRef(false);

  const once = async (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    try {
      await work();
    } finally {
      inFlight.current = false;
    }
  };

  const compute = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const [ratios, counts] = await Promise.all([
        send({ command: "compute_ratios", args: { from, to } }, "ratio_report"),
        send({ command: "activity_statistics", args: { from, to } }, "activity_stats"),
      ]);
      if (!ratios.ok) {
        setNotice({ kind: "refused", code: ratios.code, detail: ratios.detail });
        return;
      }
      setReport(ratios.value);
      setActivity(counts.ok ? counts.value : undefined);
      setNotice({ kind: "done", text: `Ratios for ${from} to ${to}.` });
    });
  };

  const rebuild = () => {
    void once(async () => {
      const reply = await send({ command: "rebuild_read_models", args: {} }, "cache_stats");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({
        kind: "done",
        text: `The read models are rebuilt: ${reply.value.ratio_entries} ratio reports and ${reply.value.activity_entries} activity reports kept. No posting changed.`,
      });
    });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Ratios
        </h1>
        <form className="fields" onSubmit={compute} aria-label="Period">
          <label>
            From <input placeholder="YYYY-MM-DD" autoComplete="off" value={from} onChange={(event) => setFrom(event.target.value)} required />
          </label>
          <label>
            To <input placeholder="YYYY-MM-DD" autoComplete="off" value={to} onChange={(event) => setTo(event.target.value)} required />
          </label>
          <button type="submit" className="primary">
            Show ratios
          </button>
          <button type="button" onClick={rebuild}>
            Rebuild the read models
          </button>
        </form>
        <span className={report === undefined ? "status status-pending" : "status status-pass"}>
          {report === undefined ? "Not run" : `${report.ratios.length} ratios`}
        </span>
      </header>
      <Notices notice={notice} />
      {report === undefined ? (
        <section className="pane" aria-label="Ratios">
          <p className="pane-empty">Choose the period and show the ratios.</p>
        </section>
      ) : (
        <section className="pane" aria-labelledby="ratios-title">
          <div className="pane-body">
          <h2 id="ratios-title">
            {report.from} to {report.to}, {report.days} days
          </h2>
          <ul>
            {report.ratios.map((ratio) => (
              <li key={ratio.id}>
                <strong>{ratio.name}</strong>:{" "}
                {ratio.outcome === "value" ? (
                  <>
                    {ratio.display}
                    {ratio.sentence === null ? null : <span> {ratio.sentence}</span>}
                    <details>
                      <summary>The accounts behind it</summary>
                      <table>
                        <thead>
                          <tr>
                            <th scope="col">Statement</th>
                            <th scope="col">Row</th>
                            <th scope="col">Class</th>
                            <th scope="col">Amount</th>
                          </tr>
                        </thead>
                        <tbody>
                          {ratio.sources.map((source, index) => (
                            <tr key={`${source.statement}-${source.row_key}-${index}`}>
                              <td>{source.statement === "balance_sheet" ? "Balance sheet" : "Profit and loss"}</td>
                              <td>{source.row_key}</td>
                              <td>{source.class}</td>
                              <td>{source.amount}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </details>
                  </>
                ) : (
                  <span>
                    not computed. {ratio.error === null ? "" : (REFUSALS[ratio.error] ?? ratio.error)}
                    {ratio.classes.length > 0 ? ` ${ratio.classes.join(", ")}.` : ""}
                  </span>
                )}
              </li>
            ))}
          </ul>
          </div>
          {activity === undefined ? null : (
            <section className="pane-foot" aria-labelledby="activity-title">
              <h2 id="activity-title">Activity</h2>
              <p>
                Documents by type:{" "}
                {activity.by_type.length === 0 ? "none" : activity.by_type.map((row) => `${row.key} ${row.count}`).join(", ")}
              </p>
              <p>Documents by colour: {activity.by_colour.map((row) => `${row.key} ${row.count}`).join(", ")}</p>
              <p>Proposals by decision: {activity.by_decision.map((row) => `${row.key} ${row.count}`).join(", ")}</p>
            </section>
          )}
        </section>
      )}
    </main>
  );
}
