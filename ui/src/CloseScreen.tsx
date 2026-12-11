import { useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AuditTrailExportView } from "./generated/AuditTrailExportView";
import type { Checklist } from "./generated/Checklist";
import type { ItemStatus } from "./generated/ItemStatus";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// What each built-in item says in words. A pack's own item shows its id.
export const ITEM_NAMES: Record<string, string> = {
  bank_reconciled: "Bank accounts are reconciled to the month end",
  no_drafts_in_period: "No draft is dated in the month",
  control_equals_open_items: "Receivables and payables control accounts equal their open items",
  unallocated_receipts_payments: "Unallocated receipts and payments",
  suspense_zero: "Suspense accounts are zero",
  trial_balance_and_chain: "The trial balance is zero and the audit chain verifies",
  manual_journals_to_tax_accounts: "Manual journals to tax accounts",
  statutory_period_prepared: "The statutory period of the month is prepared",
  backup_age: "A recent backup exists",
  closing_snapshot: "The closing snapshot succeeded",
};

const STATUS_NAMES: Record<ItemStatus, string> = { pass: "Pass", fail: "Fail", review: "Review" };

// The Close screen: the month-end checklist built from stored data, the Close
// button for a Reviewer or the Owner, and the audit trail export. The checklist
// shows what stands in the way; it never decides. Closing sends the digest of
// the checklist that was read, so a change in the books since is refused.
export function CloseScreen({ active, titleId }: ScreenProps) {
  const [month, setMonth] = useState(today().slice(0, 7));
  const [checklist, setChecklist] = useState<Checklist | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [saveTo, setSaveTo] = useState("");
  const [exported, setExported] = useState<AuditTrailExportView | undefined>(undefined);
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

  const build = async (forMonth: string): Promise<Checklist | undefined> => {
    const reply = await send({ command: "build_checklist", args: { month: forMonth } }, "checklist");
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return undefined;
    }
    setChecklist(reply.value);
    return reply.value;
  };

  const check = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const built = await build(month);
      if (built !== undefined) {
        const failing = built.items.filter((item) => item.status === "fail").length;
        setNotice({
          kind: "done",
          text: failing === 0 ? `The checklist of ${built.month} has no failing item.` : `The checklist of ${built.month} has ${failing} failing item${failing === 1 ? "" : "s"}.`,
        });
      }
    });
  };

  const close = () => {
    if (checklist === undefined) {
      return;
    }
    void once(async () => {
      const reply = await send(
        { command: "close_month", args: { month: checklist.month, digest: checklist.digest } },
        "month_closed",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        if (reply.code === "ChecklistChanged" || reply.code === "ChecklistNotClear") {
          await build(checklist.month);
        }
        return;
      }
      setNotice({
        kind: "done",
        text: reply.value.moved
          ? `Closed ${reply.value.month}. The lock date is now ${reply.value.lock_date}.`
          : `${reply.value.month} was already closed. The lock date stays ${reply.value.lock_date}.`,
      });
      await build(checklist.month);
    });
  };

  const exportTrail = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send({ command: "export_audit_trail", args: { save_to: saveTo } }, "audit_trail_export");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setExported(reply.value);
      setNotice({ kind: "done", text: `Exported ${reply.value.row_count} audit rows to ${reply.value.saved_to}.` });
    });
  };

  const failing = checklist?.items.filter((item) => item.status === "fail").length ?? 0;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Close
        </h1>
        <label className="page-head-field">
          <span className="visually-hidden">Month</span>
          <input id="close-month" form="close-form" value={month} onChange={(event) => setMonth(event.target.value)} autoComplete="off" placeholder="2030-03" required />
        </label>
        <span className={checklist === undefined ? "status status-pending" : failing > 0 ? "status status-fail" : "status status-pass"}>
          {checklist === undefined ? "Not checked" : failing > 0 ? "Blocked" : "Ready to close"}
        </span>
      </header>
      <p className="summary">
        The checklist is built from the books as they stand. A failing item blocks the close; a Review item is
        listed for you to read and does not. A Reviewer or the Owner closes the month, which moves the lock date to
        its last day.
      </p>
      <Notices notice={notice} />

      <dl className="stats" aria-label="Where the checklist stands">
        <div className="stat">
          <dt>Pass</dt>
          <dd>{checklist === undefined ? "–" : checklist.items.filter((item) => item.status === "pass").length}</dd>
        </div>
        <div className={failing > 0 ? "stat stat-key" : "stat"}>
          <dt>Fail</dt>
          <dd>{checklist === undefined ? "–" : failing}</dd>
        </div>
        <div className="stat">
          <dt>Review</dt>
          <dd>{checklist === undefined ? "–" : checklist.items.filter((item) => item.status === "review").length}</dd>
        </div>
      </dl>

      <div className="workbench">
        <section className="pane" aria-labelledby="checklist-title">
          <div className="pane-body">
            <h2 id="checklist-title">
              {checklist === undefined ? "Checklist" : `Checklist of ${checklist.month}`}{" "}
              {checklist === undefined ? null : <span className="count">{checklist.items.length}</span>}
            </h2>
            {checklist === undefined ? (
              <p className="pane-empty">Choose a month and check it to see what stands in the way.</p>
            ) : (
              <ul className="checklist" aria-labelledby="checklist-title">
                {checklist.items.map((item) => (
                  <li key={item.id}>
                    <details>
                      <summary>
                        <strong>{STATUS_NAMES[item.status]}</strong> {ITEM_NAMES[item.id] ?? item.id}
                        {item.evidence.length === 0 ? "" : ` (${item.evidence.length} row${item.evidence.length === 1 ? "" : "s"})`}
                      </summary>
                      {item.evidence.length === 0 ? (
                        <p className="summary">Nothing to list.</p>
                      ) : (
                        <table aria-label={`Evidence for ${ITEM_NAMES[item.id] ?? item.id}`}>
                          <thead>
                            <tr>
                              <th scope="col">Record</th>
                              <th scope="col">Note</th>
                              <th scope="col" className="amount">
                                Amount in minor units
                              </th>
                            </tr>
                          </thead>
                          <tbody>
                            {item.evidence.map((row, index) => (
                              <tr key={`${row.object_ref}-${index}`}>
                                <th scope="row">{row.object_ref}</th>
                                <td>{row.note}</td>
                                <td className="amount">{row.amount_minor === null ? "" : String(row.amount_minor)}</td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      )}
                    </details>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </section>

        <aside className="pane pane-detail" aria-label="Close the month and export the audit trail">
          <form id="close-form" className="pane-body" onSubmit={check} aria-labelledby="close-form-title">
            <h2 id="close-form-title">Month to close</h2>
            <p className="summary">
              {checklist === undefined
                ? "Check the month first. The close is offered once its checklist has no failing item."
                : failing > 0
                  ? `${checklist.month} cannot be closed while an item fails.`
                  : `${checklist.month} has no failing item.`}
            </p>
            <div className="actions">
              <button type="submit" className="primary">Check the month</button>
              {checklist === undefined ? null : (
                <button type="button" className="primary" onClick={close} disabled={failing > 0}>
                  Close {checklist.month}
                </button>
              )}
            </div>
          </form>

          <form className="pane-foot" onSubmit={exportTrail} aria-labelledby="trail-form-title">
            <h2 id="trail-form-title">Export the audit trail</h2>
            <p className="summary">
              Writes every audit row to a new file, with a detached SHA-256 file beside it. The file is checked on any
              machine with <code>aurion-cli verify-trail</code>, with no vault and no key.
            </p>
            <div className="fields">
              <label>
                Save to (a path that does not exist yet)
                <input value={saveTo} onChange={(event) => setSaveTo(event.target.value)} autoComplete="off" required />
              </label>
            </div>
            <div className="actions">
              <button type="submit">Export audit trail</button>
            </div>
            {exported === undefined ? null : (
              <p className="summary" role="group" aria-label="The last export">
                Trail {exported.saved_to}: {exported.row_count} rows, head {exported.head_hash}. Check: {exported.sha256_saved_to},
                file SHA-256 {exported.file_sha256}.
              </p>
            )}
          </form>
        </aside>
      </div>
    </main>
  );
}
