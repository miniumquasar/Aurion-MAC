import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { CovenantComparison } from "./generated/CovenantComparison";
import type { CovenantLine } from "./generated/CovenantLine";
import type { CovenantRecord } from "./generated/CovenantRecord";
import type { CovenantVerdict } from "./generated/CovenantVerdict";
import type { FacilityLine } from "./generated/FacilityLine";
import type { FacilityRecord } from "./generated/FacilityRecord";
import type { FacilityStatus } from "./generated/FacilityStatus";
import type { RatioLine } from "./generated/RatioLine";
import type { TreasuryPosition } from "./generated/TreasuryPosition";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Tab = "facilities" | "covenants";

const TABS: { tab: Tab; label: string }[] = [
  { tab: "facilities", label: "Facilities" },
  { tab: "covenants", label: "Covenants" },
];

const FACILITY_STATUS: Record<FacilityStatus, { className: string; text: string }> = {
  open: { className: "status status-pass", text: "Open" },
  maturing: { className: "status status-pending", text: "Within 12 months" },
  matured: { className: "status status-fail", text: "Matured" },
  off: { className: "status status-pending", text: "Off" },
};

const VERDICT: Record<CovenantVerdict, { className: string; text: string }> = {
  pass: { className: "status status-pass", text: "Pass" },
  breach: { className: "status status-fail", text: "Breach" },
  cannot_be_tested: { className: "status status-pending", text: "Cannot be tested" },
  off: { className: "status status-pending", text: "Off" },
};

const COMPARISON: Record<CovenantComparison, string> = { at_least: "At least", at_most: "At most" };

const REASONS: Record<string, string> = {
  UnknownRatio: "The ratio is not in the ratio set, so the covenant cannot be tested.",
  MissingClass: "No account carries a class the ratio needs, so the ratio has no value.",
  ZeroDenominator: "The denominator of the ratio is zero, so the ratio has no value.",
};

// A facility as the person types it: every amount, rate and date is text the kernel reads.
type FacilityForm = {
  facilityId: string | null;
  version: number | undefined;
  name: string;
  lender: string;
  limit: string;
  drawn: string;
  drawnAsAt: string;
  interestRate: string;
  maturity: string;
  enabled: boolean;
};

type CovenantForm = {
  covenantId: string | null;
  version: number | undefined;
  name: string;
  ratioId: string;
  comparison: CovenantComparison;
  threshold: string;
  enabled: boolean;
};

function freshFacility(): FacilityForm {
  return {
    facilityId: null,
    version: undefined,
    name: "",
    lender: "",
    limit: "",
    drawn: "",
    drawnAsAt: today(),
    interestRate: "",
    maturity: "",
    enabled: true,
  };
}

function facilityFormOf(record: FacilityRecord): FacilityForm {
  return {
    facilityId: record.facility_id,
    version: record.version,
    name: record.name,
    lender: record.lender,
    limit: record.limit,
    drawn: record.drawn,
    drawnAsAt: record.drawn_as_at,
    interestRate: record.interest_rate,
    maturity: record.maturity,
    enabled: record.enabled,
  };
}

function freshCovenant(): CovenantForm {
  return { covenantId: null, version: undefined, name: "", ratioId: "", comparison: "at_least", threshold: "", enabled: true };
}

function covenantFormOf(record: CovenantRecord): CovenantForm {
  return {
    covenantId: record.covenant_id,
    version: record.version,
    name: record.name,
    ratioId: record.ratio_id,
    comparison: record.comparison,
    threshold: record.threshold,
    enabled: record.enabled,
  };
}

// Enter on a row does what a click does.
function onEnter(work: () => void) {
  return (event: { key: string; preventDefault: () => void }) => {
    if (event.key === "Enter") {
      event.preventDefault();
      work();
    }
  };
}

// The Treasury screen: facilities and covenants held beside the books, with
// the kernel's position as at a date. A save adds a version. Nothing here
// posts or drafts. Cash, headroom, liquidity, every ratio and every margin is
// the kernel's text; the screen computes none of them.
export function TreasuryScreen({ active, titleId }: ScreenProps) {
  const [asAt, setAsAt] = useState(today);
  // Undefined until the kernel has answered for the date.
  const [position, setPosition] = useState<TreasuryPosition | undefined>(undefined);
  // The ratio set does not change with the date, so a refused date keeps it.
  const [ratios, setRatios] = useState<RatioLine[]>([]);
  const [tab, setTab] = useState<Tab>("facilities");
  const [facility, setFacility] = useState<FacilityForm>(freshFacility);
  const [covenant, setCovenant] = useState<CovenantForm>(freshCovenant);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the position requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const load = useCallback(async (date: string) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "treasury_position", args: { as_at: date } }, "treasury_position");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setPosition(undefined);
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setPosition(reply.value);
    setRatios(reply.value.ratios.ratios);
  }, []);

  // Read on activation and on each whole date; a date still being typed is not asked for.
  const whole = asAt.trim().length === "YYYY-MM-DD".length;
  useEffect(() => {
    if (active && whole) {
      void load(asAt.trim());
    }
  }, [active, whole, asAt, load]);

  const guarded = async (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      await work();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const editFacility = (changes: Partial<FacilityForm>) => setFacility((current) => ({ ...current, ...changes }));
  const editCovenant = (changes: Partial<CovenantForm>) => setCovenant((current) => ({ ...current, ...changes }));

  const savedWords = (name: string, version: number, unchanged: boolean) =>
    unchanged ? `Nothing changed; ${name} stays at version ${version}.` : `Saved ${name}, version ${version}. Nothing is posted.`;

  const facilityIncomplete = [facility.name, facility.lender, facility.limit, facility.interestRate, facility.drawnAsAt, facility.maturity].some(
    (text) => text.trim() === "",
  );
  const covenantIncomplete = covenant.name.trim() === "" || covenant.ratioId === "" || covenant.threshold.trim() === "";

  const saveFacility = (event: FormEvent) => {
    event.preventDefault();
    if (facilityIncomplete) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_facility",
          args: {
            facility_id: facility.facilityId,
            name: facility.name,
            lender: facility.lender,
            limit: facility.limit,
            drawn: facility.drawn,
            drawn_as_at: facility.drawnAsAt,
            interest_rate: facility.interestRate,
            maturity: facility.maturity,
            enabled: facility.enabled,
          },
        },
        "facility_saved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = facility.facilityId !== null && reply.value.version === facility.version;
      setFacility(facilityFormOf(reply.value));
      setNotice({ kind: "done", text: savedWords(reply.value.name, reply.value.version, unchanged) });
      if (whole) {
        await load(asAt.trim());
      }
    });
  };

  const saveCovenant = (event: FormEvent) => {
    event.preventDefault();
    if (covenantIncomplete) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_covenant",
          args: {
            covenant_id: covenant.covenantId,
            name: covenant.name,
            ratio_id: covenant.ratioId,
            comparison: covenant.comparison,
            threshold: covenant.threshold,
            enabled: covenant.enabled,
          },
        },
        "covenant_saved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      const unchanged = covenant.covenantId !== null && reply.value.version === covenant.version;
      setCovenant(covenantFormOf(reply.value));
      setNotice({ kind: "done", text: savedWords(reply.value.name, reply.value.version, unchanged) });
      if (whole) {
        await load(asAt.trim());
      }
    });
  };

  const startNew = () => {
    if (tab === "facilities") {
      setFacility(freshFacility());
      document.getElementById("facility-name")?.focus();
    } else {
      setCovenant(freshCovenant());
      document.getElementById("covenant-name")?.focus();
    }
  };

  const chooseFacility = (line: FacilityLine) => {
    setFacility(facilityFormOf(line.facility));
    setNotice({ kind: "done", text: `Loaded ${line.facility.name} into the form.` });
    document.getElementById("facility-name")?.focus();
  };

  const chooseCovenant = (line: CovenantLine) => {
    setCovenant(covenantFormOf(line.covenant));
    setNotice({ kind: "done", text: `Loaded ${line.covenant.name} into the form.` });
    document.getElementById("covenant-name")?.focus();
  };

  const facilities = position?.facilities ?? [];
  const covenants = position?.covenants ?? [];
  const listed = tab === "facilities" ? facilities.length : covenants.length;
  const tabLabel = TABS.find((entry) => entry.tab === tab)?.label ?? "";
  // Why the covenant in the form cannot be tested, as the position says.
  const reason = covenants.find((line) => line.covenant.covenant_id === covenant.covenantId)?.reason ?? null;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Treasury
        </h1>
        <label className="page-head-field">
          As at
          <input
            value={asAt}
            disabled={busy}
            onChange={(event) => {
              setAsAt(event.target.value);
              // A refusal belongs to the date it was for.
              setNotice(NO_NOTICE);
            }}
            placeholder="YYYY-MM-DD"
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
      </header>
      <p className="summary">Held beside the books; nothing is posted. Covenants use the twelve months to this date.</p>
      <Notices notice={notice} />

      {position === undefined ? null : (
        <dl className="stats" aria-label={`The treasury position as at ${position.as_at}, in ${position.currency}`}>
          <div className="stat">
            <dt>Cash</dt>
            <dd>{position.cash}</dd>
          </div>
          <div className="stat">
            <dt>Undrawn headroom</dt>
            <dd>{position.headroom}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Liquidity</dt>
            <dd>{position.liquidity}</dd>
          </div>
          <div className="stat">
            <dt>Maturing within 12 months</dt>
            <dd>{position.maturing}</dd>
          </div>
          <div className="stat">
            <dt>Covenants in breach</dt>
            <dd>{position.breaches}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="treasury-list-title">
          <div className="tabs" role="tablist" aria-label="Treasury records">
            {TABS.map((entry) => (
              <button key={entry.tab} type="button" role="tab" className="tab" aria-selected={tab === entry.tab} onClick={() => setTab(entry.tab)}>
                {entry.label}
              </button>
            ))}
          </div>
          <div className="pane-body">
            <h2 id="treasury-list-title">
              {tabLabel} <span className="count">{listed}</span>
            </h2>
            {position !== undefined && listed === 0 ? (
              <p className="pane-empty">
                {tab === "facilities" ? "No facilities yet. Record the first one in the form." : "No covenants yet. Record the first one in the form."}
              </p>
            ) : null}
          </div>
          {position === undefined || listed === 0 ? null : tab === "facilities" ? (
            <table aria-labelledby="treasury-list-title">
              <thead>
                <tr>
                  <th scope="col">Facility</th>
                  <th scope="col">Lender</th>
                  <th scope="col" className="amount">
                    Limit
                  </th>
                  <th scope="col" className="amount">
                    Drawn
                  </th>
                  <th scope="col" className="amount">
                    Headroom
                  </th>
                  <th scope="col">Drawn as at</th>
                  <th scope="col">Maturity</th>
                  <th scope="col">Status</th>
                </tr>
              </thead>
              <tbody>
                {facilities.map((line) => {
                  const status = FACILITY_STATUS[line.status];
                  return (
                    <tr
                      key={line.facility.facility_id}
                      tabIndex={0}
                      className={line.facility.facility_id === facility.facilityId ? "row-action row-current" : "row-action"}
                      aria-label={`Facility ${line.facility.name} from ${line.facility.lender}: headroom ${line.headroom}, ${status.text}. Press Enter to load it into the form.`}
                      onClick={() => chooseFacility(line)}
                      onKeyDown={onEnter(() => chooseFacility(line))}
                    >
                      <th scope="row">{line.facility.name}</th>
                      <td>{line.facility.lender}</td>
                      <td className="amount">{line.facility.limit}</td>
                      <td className="amount">{line.facility.drawn}</td>
                      <td className="amount">{line.headroom}</td>
                      <td>{line.facility.drawn_as_at}</td>
                      <td>{line.facility.maturity}</td>
                      <td>
                        <span className={status.className}>{status.text}</span>
                      </td>
                    </tr>
                  );
                })}
                <tr className="total-line">
                  <th scope="row" colSpan={4}>
                    Undrawn headroom
                  </th>
                  <td className="amount">{position.headroom}</td>
                  <td colSpan={3} />
                </tr>
              </tbody>
            </table>
          ) : (
            <table aria-labelledby="treasury-list-title">
              <thead>
                <tr>
                  <th scope="col">Covenant</th>
                  <th scope="col">Ratio</th>
                  <th scope="col">Test</th>
                  <th scope="col" className="amount">
                    Value
                  </th>
                  <th scope="col" className="amount">
                    Headroom
                  </th>
                  <th scope="col">Verdict</th>
                </tr>
              </thead>
              <tbody>
                {covenants.map((line) => {
                  const verdict = VERDICT[line.verdict];
                  const test = `${COMPARISON[line.covenant.comparison]} ${line.covenant.threshold}`;
                  return (
                    <tr
                      key={line.covenant.covenant_id}
                      tabIndex={0}
                      className={line.covenant.covenant_id === covenant.covenantId ? "row-action row-current" : "row-action"}
                      aria-label={`Covenant ${line.covenant.name}: ${line.ratio_name} ${test}, ${verdict.text}. Press Enter to load it into the form.`}
                      onClick={() => chooseCovenant(line)}
                      onKeyDown={onEnter(() => chooseCovenant(line))}
                    >
                      <th scope="row">{line.covenant.name}</th>
                      <td>{line.ratio_name}</td>
                      <td>{test}</td>
                      <td className="amount">{line.value ?? "n/a"}</td>
                      <td className="amount">{line.headroom ?? "n/a"}</td>
                      <td>
                        <span className={verdict.className}>{verdict.text}</span>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label={tab === "facilities" ? "The facility in the form" : "The covenant in the form"}>
          {tab === "facilities" ? (
            <form className="pane-body" onSubmit={saveFacility} aria-labelledby="facility-form-title">
              <h2 id="facility-form-title">
                {facility.facilityId === null ? "New facility" : facility.name}
                {facility.version === undefined ? null : (
                  <>
                    {" "}
                    <span className="count">{facility.version}</span>
                  </>
                )}
              </h2>
              <div className="fields">
                <label className="wide">
                  Name
                  <input id="facility-name" value={facility.name} onChange={(event) => editFacility({ name: event.target.value })} autoComplete="off" required />
                </label>
                <label>
                  Lender
                  <input value={facility.lender} onChange={(event) => editFacility({ lender: event.target.value })} autoComplete="off" required />
                </label>
                <label>
                  Limit
                  <input
                    className="amount"
                    value={facility.limit}
                    onChange={(event) => editFacility({ limit: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    required
                  />
                </label>
                <label>
                  Drawn
                  <input
                    className="amount"
                    value={facility.drawn}
                    onChange={(event) => editFacility({ drawn: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    aria-describedby="facility-drawn-hint"
                  />
                </label>
                <label>
                  Interest rate %
                  <input
                    className="amount"
                    value={facility.interestRate}
                    onChange={(event) => editFacility({ interestRate: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    required
                  />
                </label>
                <label>
                  Drawn as at
                  <input
                    value={facility.drawnAsAt}
                    onChange={(event) => editFacility({ drawnAsAt: event.target.value })}
                    placeholder="YYYY-MM-DD"
                    autoComplete="off"
                    inputMode="numeric"
                    required
                  />
                </label>
                <label>
                  Maturity
                  <input
                    value={facility.maturity}
                    onChange={(event) => editFacility({ maturity: event.target.value })}
                    placeholder="YYYY-MM-DD"
                    autoComplete="off"
                    inputMode="numeric"
                    required
                  />
                </label>
                <label className="inline">
                  <input type="checkbox" checked={facility.enabled} onChange={(event) => editFacility({ enabled: event.target.checked })} />
                  In use
                </label>
              </div>
              <p id="facility-drawn-hint" className="hint">
                Drawn is typed, not read from the ledger.
              </p>
              <div className="actions">
                <button type="button" onClick={startNew}>
                  New
                </button>
                <button type="submit" className="primary" disabled={busy || facilityIncomplete}>
                  Save as a new version
                </button>
              </div>
            </form>
          ) : (
            <form className="pane-body" onSubmit={saveCovenant} aria-labelledby="covenant-form-title">
              <h2 id="covenant-form-title">
                {covenant.covenantId === null ? "New covenant" : covenant.name}
                {covenant.version === undefined ? null : (
                  <>
                    {" "}
                    <span className="count">{covenant.version}</span>
                  </>
                )}
              </h2>
              <div className="fields">
                <label className="wide">
                  Name
                  <input id="covenant-name" value={covenant.name} onChange={(event) => editCovenant({ name: event.target.value })} autoComplete="off" required />
                </label>
                <label>
                  Ratio
                  <select value={covenant.ratioId} onChange={(event) => editCovenant({ ratioId: event.target.value })} required>
                    <option value="">Choose a ratio</option>
                    {ratios.map((ratio) => (
                      <option key={ratio.id} value={ratio.id}>
                        {ratio.name}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  Comparison
                  <select
                    value={covenant.comparison}
                    onChange={(event) => editCovenant({ comparison: event.target.value === "at_most" ? "at_most" : "at_least" })}
                  >
                    <option value="at_least">{COMPARISON.at_least}</option>
                    <option value="at_most">{COMPARISON.at_most}</option>
                  </select>
                </label>
                <label>
                  Threshold
                  <input
                    className="amount"
                    value={covenant.threshold}
                    onChange={(event) => editCovenant({ threshold: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    aria-describedby="covenant-threshold-hint"
                    required
                  />
                </label>
                <label className="inline">
                  <input type="checkbox" checked={covenant.enabled} onChange={(event) => editCovenant({ enabled: event.target.checked })} />
                  In use
                </label>
              </div>
              <p id="covenant-threshold-hint" className="hint">
                As the Ratios screen shows it.
              </p>
              {reason === null ? null : <p className="hint">{REASONS[reason] ?? reason}</p>}
              <div className="actions">
                <button type="button" onClick={startNew}>
                  New
                </button>
                <button type="submit" className="primary" disabled={busy || covenantIncomplete}>
                  Save as a new version
                </button>
              </div>
            </form>
          )}
        </aside>
      </div>
    </main>
  );
}
