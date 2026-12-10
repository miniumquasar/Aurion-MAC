import { useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ChartSeries } from "./generated/ChartSeries";
import type { PeriodSpec } from "./generated/PeriodSpec";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// One period a line: label, first date, last date, separated by commas.
function periodsOf(text: string): PeriodSpec[] {
  return text
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line !== "")
    .map((line) => {
      const [label = "", from = "", to = ""] = line.split(",").map((part) => part.trim());
      return { label, from, to, slice_id: null };
    });
}

// The Charts screen: a trend chart (a line over the periods) and a comparison chart (a bar for
// each period) of one statement row or one ratio. Every value is a cell of a statement query or a
// ratio, shown as text beside the picture with its source; the positions are worked out by the
// kernel, so nothing is calculated here. The pictures are drawn with no remote asset.
export function ChartsScreen({ active, titleId }: ScreenProps) {
  const [subject, setSubject] = useState<"line" | "ratio">("line");
  const [statement, setStatement] = useState("profit_and_loss");
  const [key, setKey] = useState("4000");
  const [shape, setShape] = useState<"trend" | "comparison">("trend");
  const [text, setText] = useState("January,2030-01-01,2030-01-31\nFebruary,2030-02-01,2030-02-28");
  const [series, setSeries] = useState<ChartSeries | undefined>(undefined);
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

  const draw = (licensedSource: string | null) => {
    void once(async () => {
      const reply = await send(
        {
          command: "chart_series",
          args: { subject, key: key.trim(), statement, periods: periodsOf(text), licensed_source: licensedSource },
        },
        "chart_series",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setSeries(reply.value);
      setNotice({ kind: "done", text: `${reply.value.title}: ${reply.value.points.length} points.` });
    });
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    draw(null);
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Charts
        </h1>
        <span className={series === undefined ? "status status-pending" : "status status-pass"}>
          {series === undefined ? "Not drawn" : `${series.points.length} points`}
        </span>
      </header>
      <Notices notice={notice} />
      {notice.kind === "refused" && notice.code === "NoLicensedSource" ? (
        <p className="summary">No external source is licensed in this application. Your own history is the comparison: press Draw.</p>
      ) : null}
      <div className="workbench">
      {series === undefined ? (
        <section className="pane" aria-label="Chart picture">
          <p className="pane-empty">Choose what to plot and press Draw.</p>
        </section>
      ) : (
        <section className="pane" aria-labelledby="chart-title">
          <div className="pane-body">
          <h2 id="chart-title">{series.title}</h2>
          <svg viewBox="-40 -40 1080 1080" role="img" aria-label={`${shape === "trend" ? "Trend" : "Comparison"} chart of ${series.title}`} width="480" height="320">
            <rect x="0" y="0" width="1000" height="1000" fill="none" stroke="currentColor" />
            {shape === "trend" ? (
              <polyline
                fill="none"
                stroke="currentColor"
                strokeWidth="6"
                points={series.points.map((point) => `${point.x},${point.y}`).join(" ")}
              />
            ) : null}
            {series.points.map((point) =>
              shape === "trend" ? (
                <circle key={point.label} cx={point.x} cy={point.y} r="14" fill="currentColor" />
              ) : (
                <line key={point.label} x1={point.x} x2={point.x} y1={point.y} y2="1000" stroke="currentColor" strokeWidth="60" />
              ),
            )}
          </svg>
          </div>
          <table>
            <thead>
              <tr>
                <th scope="col">Period</th>
                <th scope="col">Value</th>
                <th scope="col">Source cell</th>
              </tr>
            </thead>
            <tbody>
              {series.points.map((point) => (
                <tr key={point.label}>
                  <td>{point.label}</td>
                  <td>{point.value}</td>
                  <td>{point.source}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
      )}
      <form className="pane pane-detail" onSubmit={submit} aria-label="Chart">
        <div className="pane-body">
          <h2>What to plot</h2>
          <div className="fields">
            <label>
              Plot
              <select value={subject} onChange={(event) => setSubject(event.target.value === "ratio" ? "ratio" : "line")}>
                <option value="line">a statement row</option>
                <option value="ratio">a ratio</option>
              </select>
            </label>
            <label>
              Statement
              <select value={statement} onChange={(event) => setStatement(event.target.value)} disabled={subject === "ratio"}>
                <option value="profit_and_loss">Profit and loss</option>
                <option value="balance_sheet">Balance sheet</option>
              </select>
            </label>
            <label>
              {subject === "ratio" ? "Ratio id" : "Row (account code)"}
              <input value={key} onChange={(event) => setKey(event.target.value)} required />
            </label>
            <label>
              Chart
              <select value={shape} onChange={(event) => setShape(event.target.value === "comparison" ? "comparison" : "trend")}>
                <option value="trend">Trend</option>
                <option value="comparison">Comparison</option>
              </select>
            </label>
            <label className="wide">
              Periods, one a line: label, first date, last date
              <textarea value={text} onChange={(event) => setText(event.target.value)} rows={4} cols={50} />
            </label>
          </div>
        </div>
        <div className="pane-foot">
          <div className="actions">
            <button type="submit" className="primary">
              Draw
            </button>
            <button type="button" onClick={() => draw("industry benchmark")}>
              Compare with an industry benchmark
            </button>
          </div>
        </div>
      </form>
      </div>
    </main>
  );
}
