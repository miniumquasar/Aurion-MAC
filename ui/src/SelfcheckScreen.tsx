import { useEffect, useState } from "react";

import type { ScreenProps } from "./App";
import { messageFor, send } from "./channel";
import type { SelfcheckReport } from "./generated/SelfcheckReport";
import type { SelfcheckStatus } from "./generated/SelfcheckStatus";

type Load =
  | { state: "loading" }
  | { state: "ready"; report: SelfcheckReport }
  | { state: "failed"; code: string };

const STATUS_CLASS: Record<SelfcheckStatus, string> = {
  PASS: "status status-pass",
  FAIL: "status status-fail",
  PENDING: "status status-pending",
};

// The Self-check screen: the invariant table that `aurion-cli selfcheck`
// prints, produced by the same kernel code through the `dispatch` command.
export function SelfcheckScreen({ active, titleId }: ScreenProps) {
  const [load, setLoad] = useState<Load>({ state: "loading" });

  // The checks take the kernel many seconds, so they run when the screen is
  // first opened, not while the window is starting.
  const [opened, setOpened] = useState(false);
  useEffect(() => {
    if (active) {
      setOpened(true);
    }
  }, [active]);

  useEffect(() => {
    if (!opened) {
      return;
    }
    let current = true;
    send({ command: "selfcheck", args: {} }, "selfcheck_report").then((reply) => {
      if (current) {
        setLoad(reply.ok ? { state: "ready", report: reply.value } : { state: "failed", code: reply.code });
      }
    });
    return () => {
      current = false;
    };
  }, [opened]);

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Self-check
        </h1>
        {load.state === "ready" ? (
          <span className={load.report.rows.some((row) => row.status === "FAIL") ? STATUS_CLASS.FAIL : STATUS_CLASS.PASS}>
            {load.report.rows.some((row) => row.status === "FAIL") ? "Failing" : "No failure"}
          </span>
        ) : (
          <span className={load.state === "failed" ? STATUS_CLASS.FAIL : STATUS_CLASS.PENDING}>
            {load.state === "failed" ? "Did not run" : "Running"}
          </span>
        )}
      </header>
      {load.state === "loading" && <p role="status">Running the invariant checks.</p>}
      {load.state === "failed" && (
        <p role="alert" className="failure">
          The self-check did not run: {load.code}. {messageFor(load.code)}
        </p>
      )}
      {load.state === "ready" && <ReportTable report={load.report} />}
    </main>
  );
}

function ReportTable({ report }: { report: SelfcheckReport }) {
  return (
    <>
      <p className="summary">
        Slice {report.slice}. {report.rows.length} invariants.
      </p>
      <dl className="stats" aria-label="Where the invariants stand">
        <div className="stat">
          <dt>Pass</dt>
          <dd>{report.rows.filter((row) => row.status === "PASS").length}</dd>
        </div>
        <div className={report.rows.some((row) => row.status === "FAIL") ? "stat stat-key" : "stat"}>
          <dt>Fail</dt>
          <dd>{report.rows.filter((row) => row.status === "FAIL").length}</dd>
        </div>
        <div className="stat">
          <dt>Pending</dt>
          <dd>{report.rows.filter((row) => row.status === "PENDING").length}</dd>
        </div>
      </dl>
      <section className="pane" aria-label="Invariants">
      <table>
        <thead>
          <tr>
            <th scope="col">Id</th>
            <th scope="col">Name</th>
            <th scope="col">First slice</th>
            <th scope="col">Status</th>
          </tr>
        </thead>
        <tbody>
          {report.rows.map((row) => (
            <tr key={row.id}>
              <th scope="row">{row.id}</th>
              <td className="name">{row.name}</td>
              <td>{row.first}</td>
              <td>
                <span className={STATUS_CLASS[row.status]}>{row.status}</span>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      </section>
    </>
  );
}
