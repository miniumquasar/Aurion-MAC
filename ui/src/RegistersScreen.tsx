import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { RegistersView } from "./generated/RegistersView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const WORK: [string, string][] = [
  ["bookkeeping", "Bookkeeping"],
  ["tax_returns", "Tax returns"],
  ["year_end", "Year end"],
];
const CLASSES = ["documents", "attachments", "audit_trail", "backups"];

const optional = (text: string) => (text.trim() === "" ? undefined : text.trim());

// The practice registers (E2 to E4). Every entry is a versioned vault setting, so a save adds a
// version and never rewrites one. A risk closes only with a control, test evidence, a named
// decision and a dated scope (AC34); an open critical risk holds the work it affects. A privacy
// incident is recorded for the people who act on it; AURION contacts no one (AC29). A legal hold
// on a record class stops its removal (E4).
export function RegistersScreen({ active, titleId }: ScreenProps) {
  const [view, setView] = useState<RegistersView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const inFlight = useRef(false);

  const [riskName, setRiskName] = useState("");
  const [title, setTitle] = useState("");
  const [impact, setImpact] = useState("high");
  const [affects, setAffects] = useState<string[]>(["tax_returns"]);
  const [owner, setOwner] = useState("");
  const [control, setControl] = useState("");
  const [evidence, setEvidence] = useState("");
  const [decision, setDecision] = useState("");
  const [scopeUntil, setScopeUntil] = useState("");
  const [riskState, setRiskState] = useState("open");

  const [incidentName, setIncidentName] = useState("");
  const [detected, setDetected] = useState("");
  const [parties, setParties] = useState("");
  const [controllerDuty, setControllerDuty] = useState("");
  const [processorDuty, setProcessorDuty] = useState("");
  const [incidentImpact, setIncidentImpact] = useState("");
  const [contained, setContained] = useState(false);
  const [incidentDecision, setIncidentDecision] = useState("");
  const [deadline, setDeadline] = useState("");
  const [responsible, setResponsible] = useState("");
  const [synthetic, setSynthetic] = useState(true);

  const [recordClass, setRecordClass] = useState("documents");
  const [keepYears, setKeepYears] = useState("6");
  const [legalHold, setLegalHold] = useState(false);
  const [holdReason, setHoldReason] = useState("");

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_registers", args: {} }, "registers");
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

  const save = (key: string, value: object, done: string) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    void (async () => {
      try {
        const reply = await send(
          { command: "save_vault_setting", args: { change: { kind: "setting", key, value: JSON.stringify(value) } } },
          "master_data_receipt",
        );
        if (!reply.ok) {
          setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
          return;
        }
        setNotice({ kind: "done", text: done });
        await reload();
      } finally {
        inFlight.current = false;
      }
    })();
  };

  const saveRisk = (event: FormEvent) => {
    event.preventDefault();
    save(
      `risk.${riskName.trim()}`,
      {
        title: title.trim(),
        impact,
        affects,
        owner: optional(owner),
        control: optional(control),
        evidence: optional(evidence),
        decision: optional(decision),
        scope_until: optional(scopeUntil),
        state: riskState,
      },
      `Risk ${riskName.trim()} was saved as a new version.`,
    );
  };

  const saveIncident = (event: FormEvent) => {
    event.preventDefault();
    save(
      `incident.${incidentName.trim()}`,
      {
        detected: detected.trim(),
        parties: parties.trim(),
        controller_duty: controllerDuty.trim(),
        processor_duty: processorDuty.trim(),
        impact: incidentImpact.trim(),
        contained,
        decision: incidentDecision.trim(),
        deadline: deadline.trim(),
        responsible: responsible.trim(),
        synthetic,
      },
      `Incident ${incidentName.trim()} was recorded. AURION contacted no one.`,
    );
  };

  const saveRetention = (event: FormEvent) => {
    event.preventDefault();
    save(
      `retention.${recordClass}`,
      { keep_years: keepYears.trim(), legal_hold: legalHold, hold_reason: legalHold ? optional(holdReason) : undefined },
      `The retention rule for ${recordClass} was saved as a new version.`,
    );
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Practice registers
        </h1>
      </header>
      <p className="summary">
        Risks, privacy incidents and retention rules. Each save adds a version; nothing is rewritten. AURION sends nothing and
        contacts no one: the people named here act.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-labelledby="registers-title">
          <div className="pane-body">
            <h2 id="registers-title">Risks</h2>
            {view === undefined || view.risks.length === 0 ? <p className="pane-empty">No risks recorded.</p> : null}
            {view !== undefined && view.risks.length > 0 && (
              <table aria-label="Risks">
                <thead>
                  <tr>
                    <th scope="col">Name</th>
                    <th scope="col">Risk</th>
                    <th scope="col">Impact</th>
                    <th scope="col">State</th>
                    <th scope="col">Owner</th>
                    <th scope="col">Scope until</th>
                    <th scope="col">Version</th>
                  </tr>
                </thead>
                <tbody>
                  {view.risks.map((entry) => (
                    <tr key={entry.name}>
                      <th scope="row">{entry.name}</th>
                      <td>{entry.risk.title}</td>
                      <td>{entry.risk.impact}</td>
                      <td>{entry.risk.state}</td>
                      <td>{entry.risk.owner ?? ""}</td>
                      <td>{entry.risk.scope_until ?? ""}</td>
                      <td>{entry.version}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            <h2>Privacy incidents</h2>
            {view === undefined || view.incidents.length === 0 ? <p className="pane-empty">No incidents recorded.</p> : null}
            {view !== undefined && view.incidents.length > 0 && (
              <table aria-label="Privacy incidents">
                <thead>
                  <tr>
                    <th scope="col">Name</th>
                    <th scope="col">Found</th>
                    <th scope="col">Contained</th>
                    <th scope="col">Deadline</th>
                    <th scope="col">Responsible</th>
                    <th scope="col">Rehearsal</th>
                  </tr>
                </thead>
                <tbody>
                  {view.incidents.map((entry) => (
                    <tr key={entry.name}>
                      <th scope="row">{entry.name}</th>
                      <td>{entry.incident.detected}</td>
                      <td>{entry.incident.contained ? "Yes" : "No"}</td>
                      <td>{entry.incident.deadline}</td>
                      <td>{entry.incident.responsible}</td>
                      <td>{entry.incident.synthetic ? "Yes" : "No"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            <h2>Retention</h2>
            {view === undefined || view.retention.length === 0 ? <p className="pane-empty">No retention rules recorded.</p> : null}
            {view !== undefined && view.retention.length > 0 && (
              <table aria-label="Retention">
                <thead>
                  <tr>
                    <th scope="col">Record class</th>
                    <th scope="col">Years kept</th>
                    <th scope="col">Legal hold</th>
                    <th scope="col">Reason</th>
                  </tr>
                </thead>
                <tbody>
                  {view.retention.map((entry) => (
                    <tr key={entry.class}>
                      <th scope="row">{entry.class}</th>
                      <td>{entry.rule.keep_years}</td>
                      <td>{entry.rule.legal_hold ? "Yes" : "No"}</td>
                      <td>{entry.rule.hold_reason ?? ""}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>
        </section>

        <aside className="pane pane-detail" aria-label="Record a risk, an incident or a retention rule">
          <form className="pane-body" onSubmit={saveRisk} aria-labelledby="risk-form-title">
            <h2 id="risk-form-title">Risk</h2>
            <div className="fields">
              <label>
                Name (letters, digits, - or _)
                <input value={riskName} onChange={(event) => setRiskName(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Risk
                <input value={title} onChange={(event) => setTitle(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Impact
                <select value={impact} onChange={(event) => setImpact(event.target.value)}>
                  <option value="low">Low</option>
                  <option value="medium">Medium</option>
                  <option value="high">High</option>
                  <option value="critical">Critical</option>
                </select>
              </label>
              <fieldset>
                <legend>Work it affects</legend>
                {WORK.map(([key, label]) => (
                  <label key={key}>
                    <input
                      type="checkbox"
                      checked={affects.includes(key)}
                      onChange={(event) => setAffects(event.target.checked ? [...affects, key] : affects.filter((item) => item !== key))}
                    />
                    {label}
                  </label>
                ))}
              </fieldset>
              <label>
                Owner
                <input value={owner} onChange={(event) => setOwner(event.target.value)} autoComplete="off" />
              </label>
              <label>
                Control
                <input value={control} onChange={(event) => setControl(event.target.value)} autoComplete="off" />
              </label>
              <label>
                Test evidence
                <input value={evidence} onChange={(event) => setEvidence(event.target.value)} autoComplete="off" />
              </label>
              <label>
                Decision (who, and what)
                <input value={decision} onChange={(event) => setDecision(event.target.value)} autoComplete="off" />
              </label>
              <label>
                Scope until
                <input type="date" value={scopeUntil} onChange={(event) => setScopeUntil(event.target.value)} />
              </label>
              <label>
                State
                <select value={riskState} onChange={(event) => setRiskState(event.target.value)}>
                  <option value="open">Open</option>
                  <option value="closed">Closed</option>
                </select>
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Save risk
              </button>
            </div>
          </form>

          <form className="pane-foot" onSubmit={saveIncident} aria-labelledby="incident-form-title">
            <h2 id="incident-form-title">Privacy incident</h2>
            <div className="fields">
              <label>
                Name (letters, digits, - or _)
                <input value={incidentName} onChange={(event) => setIncidentName(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Found (date and time)
                <input value={detected} onChange={(event) => setDetected(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Parties
                <input value={parties} onChange={(event) => setParties(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Controller's duty
                <input value={controllerDuty} onChange={(event) => setControllerDuty(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Processor's duty
                <input value={processorDuty} onChange={(event) => setProcessorDuty(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Assessed impact
                <input value={incidentImpact} onChange={(event) => setIncidentImpact(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                <input type="checkbox" checked={contained} onChange={(event) => setContained(event.target.checked)} />
                Disclosure stopped or contained
              </label>
              <label>
                Decision
                <input value={incidentDecision} onChange={(event) => setIncidentDecision(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Deadline
                <input type="date" value={deadline} onChange={(event) => setDeadline(event.target.value)} required />
              </label>
              <label>
                Responsible person
                <input value={responsible} onChange={(event) => setResponsible(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                <input type="checkbox" checked={synthetic} onChange={(event) => setSynthetic(event.target.checked)} />
                Rehearsal with made-up data
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Record incident
              </button>
            </div>
          </form>

          <form className="pane-foot" onSubmit={saveRetention} aria-labelledby="retention-form-title">
            <h2 id="retention-form-title">Retention</h2>
            <div className="fields">
              <label>
                Record class
                <select value={recordClass} onChange={(event) => setRecordClass(event.target.value)}>
                  {CLASSES.map((name) => (
                    <option key={name} value={name}>
                      {name}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Years kept
                <input value={keepYears} onChange={(event) => setKeepYears(event.target.value)} inputMode="numeric" autoComplete="off" required />
              </label>
              <label>
                <input type="checkbox" checked={legalHold} onChange={(event) => setLegalHold(event.target.checked)} />
                Legal hold
              </label>
              {legalHold && (
                <label>
                  Reason for the hold
                  <input value={holdReason} onChange={(event) => setHoldReason(event.target.value)} autoComplete="off" required />
                </label>
              )}
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Save retention rule
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
