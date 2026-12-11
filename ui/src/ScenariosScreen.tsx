import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import { driverLabel } from "./ForecastScreen";
import type { AccuracyFigures } from "./generated/AccuracyFigures";
import type { AccuracyRow } from "./generated/AccuracyRow";
import type { AccuracyView } from "./generated/AccuracyView";
import type { DriverView } from "./generated/DriverView";
import type { ForecastTotals } from "./generated/ForecastTotals";
import type { ForecastVersionRef } from "./generated/ForecastVersionRef";
import type { ScenarioComparison } from "./generated/ScenarioComparison";
import type { ScenarioFigures } from "./generated/ScenarioFigures";
import type { ScenarioOverride } from "./generated/ScenarioOverride";
import type { ScenarioView } from "./generated/ScenarioView";
import type { ScenariosView } from "./generated/ScenariosView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The forecast versions, the current drivers and the current scenarios, read
// on activation and again when asked.
function useScenarios(active: boolean) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [view, setView] = useState<ScenariosView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const load = useCallback(async () => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "list_scenarios", args: {} }, "scenarios");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setView(reply.value);
  }, []);

  useEffect(() => {
    if (active) {
      void load();
    }
  }, [active, load]);

  return { view, notice, setNotice, load };
}

// A forecast version as one select value: the kernel names it by two decimal texts.
export function versionKey(forecastId: string, version: string): string {
  return `${forecastId}:${version}`;
}

export function versionLabel(ref: ForecastVersionRef): string {
  return `${ref.name}, version ${ref.version}`;
}

// The forecast version a scenario is built on, by name.
function forecastOf(versions: ForecastVersionRef[], scenario: ScenarioView): string {
  const ref = versions.find((candidate) => candidate.forecast_id === scenario.forecast_id && candidate.version === scenario.forecast_version);
  return ref === undefined ? `Forecast ${scenario.forecast_id}, version ${scenario.forecast_version}` : versionLabel(ref);
}

// The kernel leaves out a figure it cannot work out.
function orNa(text: string | null): string {
  return text ?? "n/a";
}

function percentOrNa(text: string | null): string {
  return text === null ? "n/a" : `${text}%`;
}

export function labelOfDriver(drivers: DriverView[], driverId: string): string {
  const driver = drivers.find((candidate) => candidate.driver_id === driverId);
  return driver === undefined ? `Driver ${driverId}` : driverLabel(driver);
}

// An override as the person types it; the key only tells the rows apart.
type Override = { key: string; driverId: string; value: string };

function blankOverride(): Override {
  return { key: crypto.randomUUID(), driverId: "", value: "" };
}

type ScenarioForm = {
  scenarioId: string | null;
  version: number | undefined;
  name: string;
  // The forecast version as `versionKey` gives it; blank until one is chosen.
  forecast: string;
  stress: boolean;
  overrides: Override[];
};

function freshScenario(): ScenarioForm {
  return { scenarioId: null, version: undefined, name: "", forecast: "", stress: false, overrides: [blankOverride()] };
}

function scenarioFormOf(scenario: ScenarioView): ScenarioForm {
  return {
    scenarioId: scenario.scenario_id,
    version: scenario.version,
    name: scenario.name,
    forecast: versionKey(scenario.forecast_id, scenario.forecast_version),
    stress: scenario.stress,
    overrides: scenario.overrides.map((override) => ({ key: crypto.randomUUID(), driverId: override.driver_id, value: override.value })),
  };
}

const BLOCKS: { key: keyof ScenarioFigures; title: string }[] = [
  { key: "income", title: "Income" },
  { key: "expenses", title: "Expenses" },
  { key: "result", title: "Result" },
];

function FigureRow({ title, totals, labels, total }: { title: string; totals: ForecastTotals; labels: string[]; total: boolean }) {
  return (
    <tr className={total ? "total-line" : undefined}>
      <th scope="row">{title}</th>
      {labels.map((label, at) => (
        <td key={label} className="amount">
          {totals.months[at]}
        </td>
      ))}
      <td className="amount">{totals.total}</td>
    </tr>
  );
}

// The base and each scenario, with each scenario's difference from the base,
// month by month: every figure is the kernel's.
function ComparisonTable({ comparison }: { comparison: ScenarioComparison }) {
  const labels = comparison.labels;
  return (
    <table aria-labelledby="scenario-compare-title">
      <thead>
        <tr>
          <th scope="col">Line</th>
          {labels.map((label) => (
            <th key={label} scope="col" className="amount">
              {label}
            </th>
          ))}
          <th scope="col" className="amount">
            Total
          </th>
        </tr>
      </thead>
      <tbody>
        {BLOCKS.map((block) => (
          <Fragment key={block.key}>
            <FigureRow title={`${block.title}, base`} totals={comparison.base[block.key]} labels={labels} total={block.key === "result"} />
            {comparison.scenarios.map((column) => (
              <Fragment key={column.scenario_id}>
                <FigureRow title={`${block.title}, ${column.name}`} totals={column.figures[block.key]} labels={labels} total={block.key === "result"} />
                <FigureRow
                  title={`${block.title}, ${column.name}, difference`}
                  totals={column.difference[block.key]}
                  labels={labels}
                  total={block.key === "result"}
                />
              </Fragment>
            ))}
          </Fragment>
        ))}
      </tbody>
    </table>
  );
}

// The Scenarios screen: a scenario is a forecast version with some drivers
// changed, set beside the version with the current drivers. A save adds a
// version. Nothing here posts or drafts. Every figure is the kernel's text.
export function ScenariosScreen({ active, titleId }: ScreenProps) {
  const { view, notice, setNotice, load } = useScenarios(active);
  const [form, setForm] = useState<ScenarioForm>(freshScenario);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const focusTarget = useRef<string | undefined>(undefined);
  // The two scenarios set beside the saved one in the form; blank for none.
  const [picks, setPicks] = useState<[string, string]>(["", ""]);
  const [comparison, setComparison] = useState<ScenarioComparison | undefined>(undefined);
  // Counts the saves, so that a save asks for the comparison again.
  const [saves, setSaves] = useState(0);
  const compared = useRef(0);

  useEffect(() => {
    if (focusTarget.current !== undefined) {
      document.getElementById(focusTarget.current)?.focus();
      focusTarget.current = undefined;
    }
  });

  // The comparison of the saved scenario in the form, asked for on choosing,
  // on picking, after a save and on activation, since drivers change elsewhere.
  // A reply that a later request overtook is dropped.
  useEffect(() => {
    const turn = compared.current + 1;
    compared.current = turn;
    if (form.scenarioId === null) {
      setComparison(undefined);
      return;
    }
    if (!active) {
      return;
    }
    const ids = [form.scenarioId, ...picks.filter((pick) => pick !== "")];
    void send({ command: "compare_scenarios", args: { scenario_ids: ids } }, "scenario_comparison").then((reply) => {
      if (turn !== compared.current) {
        return;
      }
      if (!reply.ok) {
        setComparison(undefined);
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setComparison(reply.value);
    });
  }, [active, form.scenarioId, picks, saves, setNotice]);

  const versions = view?.versions ?? [];
  const drivers = view?.drivers ?? [];
  const scenarios = view?.scenarios ?? [];
  const ref = versions.find((candidate) => versionKey(candidate.forecast_id, candidate.version) === form.forecast);
  const driverIds = ref?.driver_ids ?? [];
  const chosen = scenarios.find((scenario) => scenario.scenario_id === form.scenarioId);
  // Only scenarios on the same forecast version can be set side by side.
  const sameVersion =
    chosen === undefined
      ? []
      : scenarios.filter(
          (scenario) =>
            scenario.scenario_id !== chosen.scenario_id &&
            scenario.forecast_id === chosen.forecast_id &&
            scenario.forecast_version === chosen.forecast_version,
        );

  const edit = (changes: Partial<ScenarioForm>) => setForm((current) => ({ ...current, ...changes }));

  const editOverride = (key: string, changes: Partial<Override>) =>
    setForm((current) => ({
      ...current,
      overrides: current.overrides.map((override) => (override.key === key ? { ...override, ...changes } : override)),
    }));

  // Another version names other drivers: an override of a driver it does not name is cleared.
  const setForecast = (forecast: string) => {
    const named = versions.find((candidate) => versionKey(candidate.forecast_id, candidate.version) === forecast)?.driver_ids ?? [];
    setForm((current) => ({
      ...current,
      forecast,
      overrides: current.overrides.map((override) => (named.includes(override.driverId) ? override : { ...override, driverId: "" })),
    }));
  };

  const addOverride = () => {
    const override = blankOverride();
    focusTarget.current = `scenario-driver-${override.key}`;
    setForm((current) => ({ ...current, overrides: [...current.overrides, override] }));
  };

  // Focus goes to the override that takes the removed one's place, or to the
  // Name field when none is left: never to the page body.
  const removeOverride = (index: number) => {
    const removed = form.overrides[index];
    if (removed === undefined) {
      return;
    }
    const neighbour = form.overrides[index + 1] ?? form.overrides[index - 1];
    focusTarget.current = neighbour === undefined ? "scenario-name" : `scenario-driver-${neighbour.key}`;
    setForm((current) => ({ ...current, overrides: current.overrides.filter((override) => override.key !== removed.key) }));
  };

  const incomplete =
    form.name.trim() === "" ||
    ref === undefined ||
    form.overrides.length === 0 ||
    form.overrides.some((override) => override.driverId === "" || override.value.trim() === "");

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (incomplete || ref === undefined || inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const overrides: ScenarioOverride[] = form.overrides.map((override) => ({ driver_id: override.driverId, value: override.value.trim() }));
      const reply = await send(
        {
          command: "save_scenario",
          args: {
            scenario_id: form.scenarioId,
            name: form.name,
            forecast_id: ref.forecast_id,
            forecast_version: ref.version,
            stress: form.stress,
            overrides,
          },
        },
        "scenario_saved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.scenarioId !== null && reply.value.version === form.version;
      setForm(scenarioFormOf(reply.value));
      setNotice({
        kind: "done",
        text: unchanged
          ? `Nothing changed; ${reply.value.name} stays at version ${reply.value.version}.`
          : `Saved ${reply.value.name}, version ${reply.value.version}. Nothing is posted.`,
      });
      setSaves((count) => count + 1);
      await load();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const startNew = () => {
    setForm(freshScenario());
    setPicks(["", ""]);
    document.getElementById("scenario-name")?.focus();
  };

  const choose = (scenario: ScenarioView) => {
    setForm(scenarioFormOf(scenario));
    setPicks(["", ""]);
    setComparison(undefined);
    setNotice({ kind: "done", text: `Loaded ${scenario.name} into the form and set it beside its base.` });
    document.getElementById("scenario-name")?.focus();
  };

  const pick = (slot: 0 | 1, scenarioId: string) => setPicks((current) => (slot === 0 ? [scenarioId, current[1]] : [current[0], scenarioId]));

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Scenarios
        </h1>
        <button type="button" className="primary" onClick={startNew}>
          New scenario
        </button>
      </header>
      <p className="summary">A scenario changes drivers in a copy of a forecast. Nothing is posted.</p>
      <Notices notice={notice} />

      {chosen === undefined ? null : (
        <dl className="stats" aria-label={`${chosen.name}, version ${chosen.version}, against its base`}>
          <div className="stat">
            <dt>Base result</dt>
            <dd>{orNa(chosen.base_result)}</dd>
          </div>
          <div className="stat">
            <dt>Scenario result</dt>
            <dd>{orNa(chosen.result)}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Difference</dt>
            <dd>{orNa(chosen.difference)}</dd>
          </div>
          <div className="stat">
            <dt>Forecast</dt>
            <dd className="stat-words">{forecastOf(versions, chosen)}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="scenarios-title">
          <div className="pane-body">
            <h2 id="scenarios-title">
              Scenarios <span className="count">{scenarios.length}</span>
            </h2>
            {view !== undefined && scenarios.length === 0 ? <p className="pane-empty">No scenarios yet. Build the first one in the form.</p> : null}
          </div>
          {scenarios.length === 0 ? null : (
            <table aria-labelledby="scenarios-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Forecast</th>
                  <th scope="col">Stress</th>
                  <th scope="col" className="amount">
                    Against base
                  </th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {scenarios.map((scenario) => (
                  <tr
                    key={scenario.scenario_id}
                    tabIndex={0}
                    className={scenario.scenario_id === form.scenarioId ? "row-action row-current" : "row-action"}
                    aria-label={`Scenario ${scenario.name} on ${forecastOf(versions, scenario)}${scenario.stress ? ", a stress test" : ""}: ${orNa(scenario.difference)} against the base, version ${scenario.version}. Press Enter to load it into the form and set it beside its base.`}
                    onClick={() => choose(scenario)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        choose(scenario);
                      }
                    }}
                  >
                    <th scope="row">{scenario.name}</th>
                    <td>{forecastOf(versions, scenario)}</td>
                    <td>{scenario.stress ? <span className="chip">Stress</span> : null}</td>
                    <td className="amount">{orNa(scenario.difference)}</td>
                    <td>{scenario.version}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The scenario in the form">
          <form className="pane-body" onSubmit={(event) => void save(event)} aria-labelledby="scenario-form-title">
            <h2 id="scenario-form-title">
              {form.scenarioId === null ? "New scenario" : form.name}
              {form.version === undefined ? null : (
                <>
                  {" "}
                  <span className="count">{form.version}</span>
                </>
              )}
            </h2>
            <div className="fields">
              <label className="wide">
                Name
                <input id="scenario-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
              </label>
              <label className="wide">
                Forecast version
                <select value={form.forecast} onChange={(event) => setForecast(event.target.value)} disabled={form.scenarioId !== null} required>
                  <option value="">Choose a forecast version</option>
                  {versions.map((candidate) => {
                    const key = versionKey(candidate.forecast_id, candidate.version);
                    return (
                      <option key={key} value={key}>
                        {versionLabel(candidate)}
                      </option>
                    );
                  })}
                </select>
              </label>
              <label className="inline">
                <input type="checkbox" checked={form.stress} onChange={(event) => edit({ stress: event.target.checked })} />
                Stress test
              </label>
            </div>
            <table className="grid" aria-label="Driver overrides">
              <thead>
                <tr>
                  <th scope="col">Driver</th>
                  <th scope="col">Value</th>
                  <th scope="col">
                    <span className="visually-hidden">Remove</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {form.overrides.map((override, index) => (
                  <tr key={override.key}>
                    <td>
                      <select
                        id={`scenario-driver-${override.key}`}
                        value={override.driverId}
                        onChange={(event) => editOverride(override.key, { driverId: event.target.value })}
                        aria-label={`Driver of override ${index + 1}`}
                      >
                        <option value="">Choose a driver</option>
                        {driverIds
                          .filter((driverId) => driverId === override.driverId || !form.overrides.some((other) => other.driverId === driverId))
                          .map((driverId) => (
                            <option key={driverId} value={driverId}>
                              {labelOfDriver(drivers, driverId)}
                            </option>
                          ))}
                      </select>
                    </td>
                    <td>
                      <input
                        className="amount"
                        value={override.value}
                        onChange={(event) => editOverride(override.key, { value: event.target.value })}
                        autoComplete="off"
                        inputMode="decimal"
                        aria-label={`Value of override ${index + 1}`}
                      />
                    </td>
                    <td>
                      <button type="button" aria-label={`Remove override ${index + 1}`} onClick={() => removeOverride(index)}>
                        Remove
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <div className="actions">
              <button type="button" onClick={addOverride} disabled={form.overrides.length >= driverIds.length}>
                Add override
              </button>
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
          </form>
        </aside>
      </div>

      {chosen === undefined ? null : (
        <section className="pane" aria-labelledby="scenario-compare-title">
          <div className="pane-body">
            <h2 id="scenario-compare-title">Side by side</h2>
            <div className="fields">
              {([0, 1] as const).map((slot) => (
                <label key={slot}>
                  Compare with
                  <span className="visually-hidden">{slot === 0 ? ", first" : ", second"}</span>
                  <select value={picks[slot]} onChange={(event) => pick(slot, event.target.value)}>
                    <option value="">None</option>
                    {sameVersion
                      .filter((scenario) => scenario.scenario_id === picks[slot] || scenario.scenario_id !== picks[slot === 0 ? 1 : 0])
                      .map((scenario) => (
                        <option key={scenario.scenario_id} value={scenario.scenario_id}>
                          {scenario.name}
                        </option>
                      ))}
                  </select>
                </label>
              ))}
            </div>
          </div>
          {comparison === undefined ? null : <ComparisonTable comparison={comparison} />}
        </section>
      )}
    </main>
  );
}

function AccuracyCells({ figures }: { figures: AccuracyFigures }) {
  return (
    <>
      <td className="amount">{figures.forecast}</td>
      <td className="amount">{figures.actual}</td>
      <td className="amount">{figures.error}</td>
      <td className="amount">{percentOrNa(figures.error_percent)}</td>
      <td className="amount">{percentOrNa(figures.mape)}</td>
      <td className="amount">{figures.excluded}</td>
    </>
  );
}

function AccuracyRows({ rows }: { rows: AccuracyRow[] }) {
  return (
    <>
      {rows.map((row) => (
        <tr key={row.code}>
          <td>{row.code}</td>
          <th scope="row">{row.name}</th>
          <AccuracyCells figures={row.figures} />
        </tr>
      ))}
    </>
  );
}

function AccuracyTotal({ title, figures }: { title: string; figures: AccuracyFigures }) {
  return (
    <tr className="total-line">
      <th scope="row" colSpan={2}>
        {title}
      </th>
      <AccuracyCells figures={figures} />
    </tr>
  );
}

// The Forecast accuracy screen: a saved forecast version against the actuals
// of its months that have ended. Every figure is the kernel's text.
export function ForecastAccuracyScreen({ active, titleId }: ScreenProps) {
  const { view, notice, setNotice } = useScenarios(active);
  const [chosen, setChosen] = useState<ForecastVersionRef | undefined>(undefined);
  const [accuracy, setAccuracy] = useState<AccuracyView | undefined>(undefined);
  const asked = useRef(0);

  // Asked for on choosing and again on activation, since a month counts once it has ended.
  // A reply that a later request overtook is dropped.
  useEffect(() => {
    const turn = asked.current + 1;
    asked.current = turn;
    if (!active || chosen === undefined) {
      return;
    }
    void send({ command: "forecast_accuracy", args: { forecast_id: chosen.forecast_id, version: chosen.version } }, "forecast_accuracy").then(
      (reply) => {
        if (turn !== asked.current) {
          return;
        }
        if (!reply.ok) {
          setAccuracy(undefined);
          setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
          return;
        }
        setAccuracy(reply.value);
      },
    );
  }, [active, chosen, setNotice]);

  const choose = (ref: ForecastVersionRef) => {
    setAccuracy(undefined);
    // A copy, so that choosing the same version again asks again.
    setChosen({ ...ref });
  };

  const versions = view?.versions ?? [];
  const chosenKey = chosen === undefined ? undefined : versionKey(chosen.forecast_id, chosen.version);
  const ended = accuracy !== undefined && accuracy.months.length > 0 ? accuracy : undefined;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Forecast accuracy
        </h1>
      </header>
      <p className="summary">Months count once ended. A version uses the drivers as they stood when saved.</p>
      <Notices notice={notice} />

      {chosen === undefined || ended === undefined ? null : (
        <dl className="stats" aria-label={`${versionLabel(chosen)} against the actuals`}>
          <div className="stat">
            <dt>Forecast</dt>
            <dd>{ended.result.forecast}</dd>
          </div>
          <div className="stat">
            <dt>Actual</dt>
            <dd>{ended.result.actual}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Error</dt>
            <dd>{ended.result.error}</dd>
          </div>
          <div className="stat">
            <dt>MAPE</dt>
            <dd>{percentOrNa(ended.result.mape)}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="accuracy-versions-title">
          <div className="pane-body">
            <h2 id="accuracy-versions-title">
              Forecast versions <span className="count">{versions.length}</span>
            </h2>
            {view !== undefined && versions.length === 0 ? <p className="pane-empty">No forecasts yet. Write one on the Rolling forecast screen.</p> : null}
          </div>
          {versions.length === 0 ? null : (
            <table aria-labelledby="accuracy-versions-title">
              <thead>
                <tr>
                  <th scope="col">Forecast</th>
                  <th scope="col">Version</th>
                  <th scope="col">Start</th>
                  <th scope="col">Months</th>
                </tr>
              </thead>
              <tbody>
                {versions.map((ref) => {
                  const key = versionKey(ref.forecast_id, ref.version);
                  return (
                    <tr
                      key={key}
                      tabIndex={0}
                      className={key === chosenKey ? "row-action row-current" : "row-action"}
                      aria-label={`${versionLabel(ref)}: from ${ref.start_month} for ${ref.months} months. Press Enter to set it against the actuals.`}
                      onClick={() => choose(ref)}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") {
                          event.preventDefault();
                          choose(ref);
                        }
                      }}
                    >
                      <th scope="row">{ref.name}</th>
                      <td>{ref.version}</td>
                      <td>{ref.start_month}</td>
                      <td>{ref.months}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-labelledby="accuracy-detail-title">
          <div className="pane-body">
            <h2 id="accuracy-detail-title">{chosen === undefined ? "Against the actuals" : versionLabel(chosen)}</h2>
            {chosen === undefined ? <p className="pane-empty">Choose a forecast version.</p> : null}
            {accuracy !== undefined && ended === undefined ? <p className="pane-empty">No month of this forecast has ended yet.</p> : null}
            {ended === undefined ? null : (
              <dl className="facts">
                <dt>Months counted</dt>
                <dd>
                  {ended.months.length} from {ended.months[0]}
                </dd>
              </dl>
            )}
            <p className="hint">MAPE: mean monthly error as a percentage of forecast; zero-forecast months left out, counted.</p>
          </div>
        </aside>
      </div>

      {ended === undefined ? null : (
        <section className="pane" aria-labelledby="accuracy-lines-title">
          <div className="pane-body">
            <h2 id="accuracy-lines-title">By line</h2>
          </div>
          <table aria-labelledby="accuracy-lines-title">
            <thead>
              <tr>
                <th scope="col">Code</th>
                <th scope="col">Account</th>
                <th scope="col" className="amount">
                  Forecast
                </th>
                <th scope="col" className="amount">
                  Actual
                </th>
                <th scope="col" className="amount">
                  Error
                </th>
                <th scope="col" className="amount">
                  Error %
                </th>
                <th scope="col" className="amount">
                  MAPE
                </th>
                <th scope="col" className="amount">
                  Months left out
                </th>
              </tr>
            </thead>
            <tbody>
              <AccuracyRows rows={ended.rows.filter((row) => row.income)} />
              <AccuracyTotal title="Total income" figures={ended.income} />
              <AccuracyRows rows={ended.rows.filter((row) => !row.income)} />
              <AccuracyTotal title="Total expenses" figures={ended.expenses} />
              <AccuracyTotal title="Result" figures={ended.result} />
            </tbody>
          </table>
        </section>
      )}
    </main>
  );
}

// The Stress tests screen: the scenarios marked as stress tests, against
// their base. It only reads; a stress test is built on the Scenarios screen.
export function StressTestsScreen({ active, titleId }: ScreenProps) {
  const { view, notice } = useScenarios(active);
  const [chosenId, setChosenId] = useState<string | undefined>(undefined);

  const versions = view?.versions ?? [];
  const drivers = view?.drivers ?? [];
  const stress = (view?.scenarios ?? []).filter((scenario) => scenario.stress);
  const chosen = stress.find((scenario) => scenario.scenario_id === chosenId);

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Stress tests
        </h1>
      </header>
      <p className="summary">Scenarios marked as stress tests, against their base.</p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label="Stress tests">
          <div className="stat stat-key">
            <dt>Stress tests</dt>
            <dd>{stress.length}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="stress-title">
          <div className="pane-body">
            <h2 id="stress-title">
              Stress tests <span className="count">{stress.length}</span>
            </h2>
            {view !== undefined && stress.length === 0 ? (
              <p className="pane-empty">No stress tests yet. Mark a scenario as a stress test on the Scenarios screen.</p>
            ) : null}
          </div>
          {stress.length === 0 ? null : (
            <table aria-labelledby="stress-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Forecast</th>
                  <th scope="col" className="amount">
                    Base result
                  </th>
                  <th scope="col" className="amount">
                    Stress result
                  </th>
                  <th scope="col" className="amount">
                    Difference
                  </th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {stress.map((scenario) => (
                  <tr
                    key={scenario.scenario_id}
                    tabIndex={0}
                    className={scenario.scenario_id === chosenId ? "row-action row-current" : "row-action"}
                    aria-label={`Stress test ${scenario.name} on ${forecastOf(versions, scenario)}: base result ${orNa(scenario.base_result)}, stress result ${orNa(scenario.result)}, difference ${orNa(scenario.difference)}, version ${scenario.version}. Press Enter to show its overrides.`}
                    onClick={() => setChosenId(scenario.scenario_id)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        setChosenId(scenario.scenario_id);
                      }
                    }}
                  >
                    <th scope="row">{scenario.name}</th>
                    <td>{forecastOf(versions, scenario)}</td>
                    <td className="amount">{orNa(scenario.base_result)}</td>
                    <td className="amount">{orNa(scenario.result)}</td>
                    <td className="amount">{orNa(scenario.difference)}</td>
                    <td>{scenario.version}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-labelledby="stress-detail-title">
          <div className="pane-body">
            <h2 id="stress-detail-title">{chosen === undefined ? "Overrides" : chosen.name}</h2>
            {chosen === undefined ? (
              <p className="pane-empty">Choose a stress test.</p>
            ) : (
              <dl className="facts">
                <dt>Forecast</dt>
                <dd>{forecastOf(versions, chosen)}</dd>
                {chosen.overrides.map((override) => {
                  const driver = drivers.find((candidate) => candidate.driver_id === override.driver_id);
                  const unit = driver?.kind === "percent" ? "%" : "";
                  return (
                    <Fragment key={override.driver_id}>
                      <dt>{driver === undefined ? `Driver ${override.driver_id}` : driver.name}</dt>
                      <dd>{driver === undefined ? override.value : `${override.value}${unit}, in place of ${driver.value}${unit}`}</dd>
                    </Fragment>
                  );
                })}
              </dl>
            )}
          </div>
        </aside>
      </div>
    </main>
  );
}
