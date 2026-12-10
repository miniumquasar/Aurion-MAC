import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import type { StatutoryPeriodRecord } from "./generated/StatutoryPeriodRecord";

// The Statutory periods screen: the periods a tax obligation is reported in, with
// dates typed by hand. A Finalised period refuses a tax-affecting posting dated in
// it; a Reviewer or the Owner finalises it, and returning it to Open needs a reason.
export function StatutoryScreen({ active, titleId }: ScreenProps) {
  const [periods, setPeriods] = useState<StatutoryPeriodRecord[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [obligation, setObligation] = useState("manual");
  const [code, setCode] = useState("");
  const [start, setStart] = useState("");
  const [end, setEnd] = useState("");
  const [reasons, setReasons] = useState<Record<string, string>>({});
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_statutory_periods", args: {} }, "statutory_period_list");
    if (reply.ok) {
      setPeriods(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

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

  const define = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send(
        { command: "define_statutory_period", args: { obligation, code, start, end } },
        "created",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      setNotice({ kind: "done", text: `Defined the period ${code}, ${start} to ${end}.` });
      setCode("");
      setStart("");
      setEnd("");
      await reload();
    });
  };

  const move = (period: StatutoryPeriodRecord, to: "finalised" | "open") => {
    const reason = reasons[period.statutory_period_id] ?? "";
    void once(async () => {
      const reply = await send(
        {
          command: "transition_statutory_period",
          args: {
            statutory_period_id: period.statutory_period_id,
            to,
            reason: reason.trim() === "" ? undefined : reason,
          },
        },
        "statutory_state",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      setNotice({ kind: "done", text: `The period ${period.code} is now ${reply.value.state}.` });
      await reload();
    });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Statutory periods
        </h1>
      </header>
      <p className="summary">
        A statutory period is a span a tax obligation is reported in. Its dates are typed by hand. A Finalised
        period refuses a tax-affecting posting dated in it. Returning it to Open needs a reason.
      </p>
      <Notices notice={notice} />

      <dl className="stats" aria-label="Where the statutory periods stand">
        <div className="stat">
          <dt>Open</dt>
          <dd>{periods.filter((period) => period.state === "open").length}</dd>
        </div>
        <div className="stat">
          <dt>Prepared</dt>
          <dd>{periods.filter((period) => period.state === "prepared").length}</dd>
        </div>
        <div className="stat">
          <dt>Finalised</dt>
          <dd>{periods.filter((period) => period.state === "finalised").length}</dd>
        </div>
      </dl>

      <div className="workbench">
        <section className="pane" aria-labelledby="periods-title">
          <div className="pane-body">
            <h2 id="periods-title">
              Periods <span className="count">{periods.length}</span>
            </h2>
            {periods.length === 0 ? <p className="pane-empty">No statutory period yet.</p> : null}
          </div>
          {periods.length === 0 ? null : (
            <table aria-labelledby="periods-title">
              <thead>
                <tr>
                  <th scope="col">Code</th>
                  <th scope="col">Obligation</th>
                  <th scope="col">First day</th>
                  <th scope="col">Last day</th>
                  <th scope="col">State</th>
                  <th scope="col">Reason to reopen</th>
                  <th scope="col">Action</th>
                </tr>
              </thead>
              <tbody>
                {periods.map((period) => (
                  <tr key={period.statutory_period_id}>
                    <th scope="row">{period.code}</th>
                    <td>{period.obligation}</td>
                    <td>{period.start}</td>
                    <td>{period.end}</td>
                    <td>
                      <span className={period.state === "finalised" ? "status status-pass" : "status status-pending"}>
                        {period.state === "open" ? "Open" : period.state === "prepared" ? "Prepared" : "Finalised"}
                      </span>
                    </td>
                    <td>
                      {period.state !== "open" ? (
                        <input
                          aria-label={`Reason to reopen ${period.code}`}
                          value={reasons[period.statutory_period_id] ?? ""}
                          onChange={(event) => setReasons({ ...reasons, [period.statutory_period_id]: event.target.value })}
                          autoComplete="off"
                        />
                      ) : null}
                    </td>
                    <td>
                      {period.state !== "finalised" ? (
                        <button type="button" onClick={() => move(period, "finalised")}>
                          Finalise
                        </button>
                      ) : null}
                      {period.state !== "open" ? (
                        <button type="button" onClick={() => move(period, "open")}>
                          Return to Open
                        </button>
                      ) : null}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="Define a statutory period">
          <form className="pane-body" onSubmit={define} aria-labelledby="period-form-title">
            <h2 id="period-form-title">New statutory period</h2>
            <div className="fields">
              <label>
                Obligation
                <input value={obligation} onChange={(event) => setObligation(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Code
                <input id="period-code" value={code} onChange={(event) => setCode(event.target.value)} autoComplete="off" placeholder="2030-Q1" required />
              </label>
              <label>
                First day
                <input value={start} onChange={(event) => setStart(event.target.value)} autoComplete="off" placeholder="2030-01-01" required />
              </label>
              <label>
                Last day
                <input value={end} onChange={(event) => setEnd(event.target.value)} autoComplete="off" placeholder="2030-03-31" required />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Define period
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
