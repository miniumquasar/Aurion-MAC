import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { DrillProps, ScreenProps } from "./App";
import { send, today } from "./channel";
import type { StatementLineRecord } from "./generated/StatementLineRecord";
import type { StatementReport } from "./generated/StatementReport";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type StatementProps = ScreenProps &
  DrillProps & {
    kind: "profit_and_loss" | "balance_sheet";
  };

// A total line closes a section; the result closes the profit and loss. The
// screen only styles them: every figure is the kernel's `display` text.
export function isTotal(line: StatementLineRecord): boolean {
  return line.cell.row_key.startsWith("total.") || line.cell.row_key === "result";
}

// The code column holds an account's code; fixed lines have none.
export function codeOf(line: StatementLineRecord): string {
  return isTotal(line) || line.cell.row_key === "current_earnings" ? "" : line.cell.row_key;
}

// The Profit and loss and Balance sheet screens. Each cell shows the text
// the kernel wrote and opens the postings that sum to it; the screen adds
// nothing and negates nothing.
export function StatementScreen({ kind, active, titleId, onDrill }: StatementProps) {
  const profit = kind === "profit_and_loss";
  const [from, setFrom] = useState(() => `${new Date().getFullYear()}-01-01`);
  const [to, setTo] = useState(today);
  const [report, setReport] = useState<StatementReport | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // The dates the report on screen was run for.
  const shown = useRef<{ from: string; to: string } | undefined>(undefined);

  const run = useCallback(
    async (start: string, end: string, announce: boolean) => {
      const reply = profit
        ? await send({ command: "profit_and_loss", args: { from: start, to: end } }, "statement")
        : await send({ command: "balance_sheet", args: { as_at: end } }, "statement");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      shown.current = { from: start, to: end };
      setReport(reply.value);
      if (announce) {
        setNotice({
          kind: "done",
          text: profit
            ? `Profit and loss from ${reply.value.from} to ${reply.value.to}.`
            : `Balance sheet as at ${reply.value.to}.`,
        });
      }
    },
    [profit],
  );

  // A report that is already on screen is read again when the screen is
  // shown, so a journal reversed from the Posting list is seen here.
  useEffect(() => {
    if (active && shown.current !== undefined) {
      void run(shown.current.from, shown.current.to, false);
    }
  }, [active, run]);

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void run(from, to, true);
  };

  const cellId = (line: StatementLineRecord) => `${kind}-cell-${line.cell.row_key}`;

  const open = (line: StatementLineRecord, statement: StatementReport) =>
    onDrill({
      target: { target: "cell", value: line.cell },
      title: profit
        ? `Postings of ${line.label} from ${statement.from} to ${statement.to}`
        : `Postings of ${line.label} as at ${statement.to}`,
      back: kind,
      backFocusId: cellId(line),
    });

  const heading = profit ? "Profit and loss" : "Balance sheet";

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          {heading}
        </h1>
        <form className="fields" onSubmit={onSubmit} aria-label={`${heading} dates`}>
          {profit && (
            <label>
              From
              <input
                value={from}
                onChange={(event) => setFrom(event.target.value)}
                placeholder="YYYY-MM-DD"
                autoComplete="off"
                inputMode="numeric"
              />
            </label>
          )}
          <label>
            {profit ? "To" : "As at"}
            <input
              value={to}
              onChange={(event) => setTo(event.target.value)}
              placeholder="YYYY-MM-DD"
              autoComplete="off"
              inputMode="numeric"
            />
          </label>
          <button type="submit" className="primary">
            Run <kbd>Enter</kbd>
          </button>
        </form>
        <span className={report === undefined ? "status status-pending" : "status status-pass"}>
          {report === undefined ? "Not run" : profit ? `${report.from} to ${report.to}` : `As at ${report.to}`}
        </span>
      </header>
      <p className="summary">
        {profit
          ? "Both dates are included."
          : "Everything posted up to and including the date, with the current earnings of the income and expense accounts."}{" "}
        Enter on a line opens the postings behind it.
      </p>
      <Notices notice={notice} />

      <section className="pane" aria-label={heading}>
        {report === undefined ? (
          <p className="pane-empty">Choose the {profit ? "dates" : "date"} and run the report.</p>
        ) : (
        <table aria-label={profit ? `Profit and loss from ${report.from} to ${report.to}` : `Balance sheet as at ${report.to}`}>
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
            {report.lines.map((line) => (
              <tr
                key={line.cell.row_key}
                id={cellId(line)}
                tabIndex={0}
                className={isTotal(line) ? "row-action total-line" : "row-action"}
                onClick={() => open(line, report)}
                onKeyDown={(event) => {
                  if (event.key === "Enter" && event.target === event.currentTarget) {
                    event.preventDefault();
                    open(line, report);
                  }
                }}
              >
                <td className="name">{codeOf(line)}</td>
                <th scope="row">{line.label}</th>
                <td className="amount">{line.display}</td>
              </tr>
            ))}
          </tbody>
        </table>
        )}
      </section>
    </main>
  );
}
