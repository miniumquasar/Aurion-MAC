import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { Screen, ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountantChecklistView } from "./generated/AccountantChecklistView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type ChecklistProps = ScreenProps & { onNavigate: (screen: Screen) => void };

const GROUPS: [string, string][] = [
  ["opening_and_imports", "Opening and imports"],
  ["periods_and_locks", "Periods and locks"],
  ["vat_and_return", "VAT and the return"],
  ["backups_and_restores", "Backups and restores"],
  ["practice_controls", "Practice controls"],
  ["decisions", "Decisions"],
];
const STATES: Record<string, string> = { passed: "Passed", failed: "Failed", decide: "Needs a decision" };

// The accountant's checklist (plan section 35, tranche G). Every check is computed by the kernel
// from the book when the page is shown; Open goes to the screen that holds the figure. A decision
// is a versioned record with its reason and evidence; the kernel writes the engine setting it
// governs, so later drafts and returns read it, and never changes a posted figure. A decision dated
// on or before the lock date needs your own password. Reviewer and Owner only.
export function AccountantChecklistScreen({ active, titleId, onNavigate }: ChecklistProps) {
  const [view, setView] = useState<AccountantChecklistView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const inFlight = useRef(false);
  const [key, setKey] = useState("");
  const [choice, setChoice] = useState("");
  const [reason, setReason] = useState("");
  const [evidence, setEvidence] = useState("");
  const [effectiveFrom, setEffectiveFrom] = useState("");
  const [passphrase, setPassphrase] = useState("");

  const reload = useCallback(async () => {
    const reply = await send({ command: "accountant_checklist", args: {} }, "accountant_checklist");
    if (reply.ok) {
      setView(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const decision = view?.decisions.find((item) => item.key === key);

  const record = (event: FormEvent) => {
    event.preventDefault();
    if (inFlight.current || decision === undefined) {
      return;
    }
    inFlight.current = true;
    void (async () => {
      try {
        const reply = await send(
          {
            command: "record_decision",
            args: {
              key,
              choice,
              reason,
              evidence,
              effective_from: effectiveFrom,
              passphrase: passphrase === "" ? undefined : passphrase,
            },
          },
          "decision_receipt",
        );
        setPassphrase("");
        if (!reply.ok) {
          setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
          return;
        }
        const engine = reply.value.engine_setting_written ? " The engine setting now reads it." : "";
        const posted =
          reply.value.affected_posted_documents === 0
            ? ""
            : ` ${reply.value.affected_posted_documents} posted documents dated from ${effectiveFrom} keep their figures; review them and post any adjustment yourself.`;
        setNotice({ kind: "done", text: `Decision recorded as version ${reply.value.version}.${engine}${posted}` });
        await reload();
      } finally {
        inFlight.current = false;
      }
    })();
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Accountant's checklist
        </h1>
      </header>
      <p className="summary">
        Every check is worked out from the book now. Decisions are kept with who made them, when, why and on what evidence;
        posted figures never change.
        {view?.lock_date ? ` The books are locked up to ${view.lock_date}.` : ""}
      </p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-label="Checks">
          <div className="pane-body">
            {view === undefined ? <p className="pane-empty">The checks have not been read yet.</p> : null}
            {view !== undefined &&
              GROUPS.map(([group, label]) => (
                <table key={group} aria-label={label}>
                  <caption>{label}</caption>
                  <thead>
                    <tr>
                      <th scope="col">Check</th>
                      <th scope="col">State</th>
                      <th scope="col">Detail</th>
                      <th scope="col">Figure</th>
                    </tr>
                  </thead>
                  <tbody>
                    {view.checks
                      .filter((check) => check.group === group)
                      .map((check) => (
                        <tr key={check.id}>
                          <th scope="row">{check.label}</th>
                          <td>{STATES[check.state] ?? check.state}</td>
                          <td>{check.detail}</td>
                          <td>
                            <button type="button" onClick={() => onNavigate(check.screen as Screen)}>
                              Open
                            </button>
                          </td>
                        </tr>
                      ))}
                  </tbody>
                </table>
              ))}
          </div>
        </section>

        <aside className="pane pane-detail" aria-label="Record a decision">
          <form className="pane-body" onSubmit={record} aria-labelledby="decision-form-title">
            <h2 id="decision-form-title">Record a decision</h2>
            <div className="fields">
              <label>
                Decision
                <select
                  value={key}
                  onChange={(event) => {
                    setKey(event.target.value);
                    setChoice("");
                  }}
                  required
                >
                  <option value="">Choose a decision</option>
                  {view?.decisions.map((item) => (
                    <option key={item.key} value={item.key}>
                      {item.question}
                    </option>
                  ))}
                </select>
              </label>
              {decision !== undefined && (
                <p className="summary">
                  {decision.current
                    ? `Now: ${decision.choices.find((item) => item.value === decision.current?.choice)?.label ?? decision.current.choice}, from ${decision.current.effective_from}, version ${decision.version}, by ${decision.decided_by ?? "an unknown user"} at ${decision.decided_at ?? ""}.`
                    : "Not decided yet."}
                  {decision.engine_setting ? ` The engine reads ${decision.engine_setting}: ${decision.engine_value ?? "its default"}.` : ""}
                </p>
              )}
              <label>
                Choice
                <select value={choice} onChange={(event) => setChoice(event.target.value)} required>
                  <option value="">Choose</option>
                  {decision?.choices.map((item) => (
                    <option key={item.value} value={item.value}>
                      {item.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Reason
                <input value={reason} onChange={(event) => setReason(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Evidence
                <input value={evidence} onChange={(event) => setEvidence(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Effective from
                <input type="date" value={effectiveFrom} onChange={(event) => setEffectiveFrom(event.target.value)} required />
              </label>
              <label>
                Your password (only for a date on or before the lock date)
                <input
                  type="password"
                  value={passphrase}
                  onChange={(event) => setPassphrase(event.target.value)}
                  autoComplete="current-password"
                />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Record decision
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
