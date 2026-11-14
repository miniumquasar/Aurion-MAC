import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";

import type { SelfcheckReport } from "./generated/SelfcheckReport";
import type { SelfcheckRequest } from "./generated/SelfcheckRequest";
import type { SelfcheckStatus } from "./generated/SelfcheckStatus";

type Load =
  | { state: "loading" }
  | { state: "ready"; report: SelfcheckReport }
  | { state: "failed"; message: string };

const STATUS_CLASS: Record<SelfcheckStatus, string> = {
  PASS: "status status-pass",
  FAIL: "status status-fail",
  PENDING: "status status-pending",
};

// The Self-check screen: the invariant table that `aurion-cli selfcheck`
// prints, produced by the same kernel code through the `dispatch` command.
export function App() {
  const [load, setLoad] = useState<Load>({ state: "loading" });

  useEffect(() => {
    let current = true;
    const request: SelfcheckRequest = {};
    invoke<SelfcheckReport>("dispatch", { request })
      .then((report) => {
        if (current) {
          setLoad({ state: "ready", report });
        }
      })
      .catch((error: unknown) => {
        if (current) {
          setLoad({ state: "failed", message: String(error) });
        }
      });
    return () => {
      current = false;
    };
  }, []);

  return (
    <main className="screen">
      <h1>Self-check</h1>
      {load.state === "loading" && <p role="status">Running the invariant checks.</p>}
      {load.state === "failed" && (
        <p role="alert" className="failure">
          The self-check did not run: {load.message}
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
    </>
  );
}
