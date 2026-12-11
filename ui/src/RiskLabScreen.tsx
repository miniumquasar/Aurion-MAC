import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { RiskFigures } from "./generated/RiskFigures";
import type { SimulatedDriver } from "./generated/SimulatedDriver";
import type { SimulationRunView } from "./generated/SimulationRunView";
import type { SimulationsView } from "./generated/SimulationsView";
import type { SimulationView } from "./generated/SimulationView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { labelOfDriver, versionKey, versionLabel } from "./ScenariosScreen";

// The kernel refuses more drivers than this.
const MAX_DRIVERS = 5;

// A driver as the person types it; the key only tells the rows apart.
type Draw = { key: string; driverId: string; low: string; mostLikely: string; high: string };

function blankDraw(): Draw {
  return { key: crypto.randomUUID(), driverId: "", low: "", mostLikely: "", high: "" };
}

type SimulationForm = {
  simulationId: string | null;
  version: number | undefined;
  name: string;
  // The forecast version as `versionKey` gives it; blank until one is chosen.
  forecast: string;
  runs: string;
  seed: string;
  draws: Draw[];
};

function freshSimulation(): SimulationForm {
  return { simulationId: null, version: undefined, name: "", forecast: "", runs: "1000", seed: "1", draws: [blankDraw()] };
}

function simulationFormOf(simulation: SimulationView): SimulationForm {
  return {
    simulationId: simulation.simulation_id,
    version: simulation.version,
    name: simulation.name,
    forecast: versionKey(simulation.forecast_id, simulation.forecast_version),
    runs: simulation.runs,
    seed: simulation.seed,
    draws: simulation.drivers.map((driver) => ({
      key: crypto.randomUUID(),
      driverId: driver.driver_id,
      low: driver.low,
      mostLikely: driver.most_likely ?? "",
      high: driver.high,
    })),
  };
}

function FigureCells({ figures }: { figures: RiskFigures }) {
  return (
    <>
      <td className="amount">{figures.p10}</td>
      <td className="amount">{figures.p50}</td>
      <td className="amount">{figures.p90}</td>
      <td className="amount">{figures.mean}</td>
      <td className="amount">{figures.below_zero}%</td>
    </>
  );
}

// The Risk lab screen: a simulation draws some drivers of a forecast version
// between a low and a high, runs the forecast many times and gives the spread
// of the result. A save adds a version. Nothing here posts or drafts. Every
// figure is the kernel's text.
export function RiskLabScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [view, setView] = useState<SimulationsView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [form, setForm] = useState<SimulationForm>(freshSimulation);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const focusTarget = useRef<string | undefined>(undefined);
  const [run, setRun] = useState<SimulationRunView | undefined>(undefined);
  const [running, setRunning] = useState(false);
  // Count the requests: a reply that a later request overtook is dropped.
  const listed = useRef(0);
  const ran = useRef(0);

  const load = useCallback(async () => {
    const turn = listed.current + 1;
    listed.current = turn;
    const reply = await send({ command: "list_simulations", args: {} }, "simulations");
    if (turn !== listed.current) {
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

  useEffect(() => {
    if (focusTarget.current !== undefined) {
      document.getElementById(focusTarget.current)?.focus();
      focusTarget.current = undefined;
    }
  });

  const runSimulation = async (simulationId: string) => {
    const turn = ran.current + 1;
    ran.current = turn;
    setRun(undefined);
    setRunning(true);
    const reply = await send({ command: "run_simulation", args: { simulation_id: simulationId } }, "simulation_run");
    if (turn !== ran.current) {
      return;
    }
    setRunning(false);
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setRun(reply.value);
  };

  // Forget any run in flight, so its reply is dropped.
  const dropRun = () => {
    ran.current = ran.current + 1;
    setRun(undefined);
    setRunning(false);
  };

  const versions = view?.versions ?? [];
  const drivers = view?.drivers ?? [];
  const simulations = view?.simulations ?? [];
  const ref = versions.find((candidate) => versionKey(candidate.forecast_id, candidate.version) === form.forecast);
  const driverIds = ref?.driver_ids ?? [];

  // The forecast version a simulation is built on, by name.
  const forecastOf = (simulation: SimulationView) => {
    const built = versions.find((candidate) => candidate.forecast_id === simulation.forecast_id && candidate.version === simulation.forecast_version);
    return built === undefined ? `Forecast ${simulation.forecast_id}, version ${simulation.forecast_version}` : versionLabel(built);
  };

  const edit = (changes: Partial<SimulationForm>) => setForm((current) => ({ ...current, ...changes }));

  const editDraw = (key: string, changes: Partial<Draw>) =>
    setForm((current) => ({ ...current, draws: current.draws.map((draw) => (draw.key === key ? { ...draw, ...changes } : draw)) }));

  // Another version names other drivers: a driver it does not name is cleared.
  const setForecast = (forecast: string) => {
    const named = versions.find((candidate) => versionKey(candidate.forecast_id, candidate.version) === forecast)?.driver_ids ?? [];
    setForm((current) => ({
      ...current,
      forecast,
      draws: current.draws.map((draw) => (named.includes(draw.driverId) ? draw : { ...draw, driverId: "" })),
    }));
  };

  const addDraw = () => {
    const draw = blankDraw();
    focusTarget.current = `risk-driver-${draw.key}`;
    setForm((current) => ({ ...current, draws: [...current.draws, draw] }));
  };

  // Focus goes to the driver that takes the removed one's place, or to the
  // Name field when none is left: never to the page body.
  const removeDraw = (index: number) => {
    const removed = form.draws[index];
    if (removed === undefined) {
      return;
    }
    const neighbour = form.draws[index + 1] ?? form.draws[index - 1];
    focusTarget.current = neighbour === undefined ? "risk-name" : `risk-driver-${neighbour.key}`;
    setForm((current) => ({ ...current, draws: current.draws.filter((draw) => draw.key !== removed.key) }));
  };

  const incomplete =
    form.name.trim() === "" ||
    ref === undefined ||
    form.runs.trim() === "" ||
    form.seed.trim() === "" ||
    form.draws.length === 0 ||
    form.draws.some((draw) => draw.driverId === "" || draw.low.trim() === "" || draw.high.trim() === "");

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (incomplete || ref === undefined || inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const spreads: SimulatedDriver[] = form.draws.map((draw) => ({
        driver_id: draw.driverId,
        low: draw.low.trim(),
        high: draw.high.trim(),
        most_likely: draw.mostLikely.trim() === "" ? null : draw.mostLikely.trim(),
      }));
      const reply = await send(
        {
          command: "save_simulation",
          args: {
            simulation_id: form.simulationId,
            name: form.name,
            forecast_id: ref.forecast_id,
            forecast_version: ref.version,
            drivers: spreads,
            runs: form.runs.trim(),
            seed: form.seed.trim(),
          },
        },
        "simulation_saved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.simulationId !== null && reply.value.version === form.version;
      setForm(simulationFormOf(reply.value));
      setNotice({
        kind: "done",
        text: unchanged
          ? `Nothing changed; ${reply.value.name} stays at version ${reply.value.version}.`
          : `Saved ${reply.value.name}, version ${reply.value.version}. Nothing is posted.`,
      });
      void runSimulation(reply.value.simulation_id);
      await load();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const startNew = () => {
    setForm(freshSimulation());
    dropRun();
    document.getElementById("risk-name")?.focus();
  };

  const choose = (simulation: SimulationView) => {
    setForm(simulationFormOf(simulation));
    setNotice({ kind: "done", text: `Loaded ${simulation.name} into the form; running it.` });
    void runSimulation(simulation.simulation_id);
    document.getElementById("risk-name")?.focus();
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Risk lab
        </h1>
        <button type="button" className="primary" onClick={startNew}>
          New simulation
        </button>
      </header>
      <p className="summary">Drivers drawn between a low and a high. Same seed, same answer. Nothing is posted.</p>
      <Notices notice={notice} />

      {run === undefined ? null : (
        <dl className="stats" aria-label={`${run.name}, version ${run.version}, over ${run.runs} runs`}>
          <div className="stat">
            <dt>Base result</dt>
            <dd>{run.base.total}</dd>
          </div>
          <div className="stat">
            <dt>P10</dt>
            <dd>{run.total.p10}</dd>
          </div>
          <div className="stat stat-key">
            <dt>P50</dt>
            <dd>{run.total.p50}</dd>
          </div>
          <div className="stat">
            <dt>P90</dt>
            <dd>{run.total.p90}</dd>
          </div>
          <div className="stat">
            <dt>Below zero</dt>
            <dd>{run.total.below_zero}%</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="simulations-title">
          <div className="pane-body">
            <h2 id="simulations-title">
              Simulations <span className="count">{simulations.length}</span>
            </h2>
            {view !== undefined && simulations.length === 0 ? <p className="pane-empty">No simulations yet. Build the first one in the form.</p> : null}
          </div>
          {simulations.length === 0 ? null : (
            <table aria-labelledby="simulations-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Forecast</th>
                  <th scope="col">Drivers</th>
                  <th scope="col">Runs</th>
                  <th scope="col">Seed</th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {simulations.map((simulation) => (
                  <tr
                    key={simulation.simulation_id}
                    tabIndex={0}
                    className={simulation.simulation_id === form.simulationId ? "row-action row-current" : "row-action"}
                    aria-label={`Simulation ${simulation.name} on ${forecastOf(simulation)}: ${simulation.drivers.length} drivers, ${simulation.runs} runs, seed ${simulation.seed}, version ${simulation.version}. Press Enter to load it into the form and run it.`}
                    onClick={() => choose(simulation)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        choose(simulation);
                      }
                    }}
                  >
                    <th scope="row">{simulation.name}</th>
                    <td>{forecastOf(simulation)}</td>
                    <td>{simulation.drivers.length}</td>
                    <td>{simulation.runs}</td>
                    <td>{simulation.seed}</td>
                    <td>{simulation.version}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The simulation in the form">
          <form className="pane-body" onSubmit={(event) => void save(event)} aria-labelledby="simulation-form-title">
            <h2 id="simulation-form-title">
              {form.simulationId === null ? "New simulation" : form.name}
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
                <input id="risk-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
              </label>
              <label className="wide">
                Forecast version
                <select value={form.forecast} onChange={(event) => setForecast(event.target.value)} disabled={form.simulationId !== null} required>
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
              <label>
                Runs
                <input value={form.runs} onChange={(event) => edit({ runs: event.target.value })} autoComplete="off" inputMode="numeric" required />
              </label>
              <label>
                Seed
                <input value={form.seed} onChange={(event) => edit({ seed: event.target.value })} autoComplete="off" inputMode="numeric" required />
              </label>
            </div>
            <table className="grid" aria-label="Drivers drawn">
              <thead>
                <tr>
                  <th scope="col">Driver</th>
                  <th scope="col" className="amount">
                    Low
                  </th>
                  <th scope="col" className="amount">
                    Most likely
                  </th>
                  <th scope="col" className="amount">
                    High
                  </th>
                  <th scope="col">
                    <span className="visually-hidden">Remove</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {form.draws.map((draw, index) => (
                  <tr key={draw.key}>
                    <td>
                      <select
                        id={`risk-driver-${draw.key}`}
                        value={draw.driverId}
                        onChange={(event) => editDraw(draw.key, { driverId: event.target.value })}
                        aria-label={`Driver ${index + 1}`}
                      >
                        <option value="">Choose a driver</option>
                        {driverIds
                          .filter((driverId) => driverId === draw.driverId || !form.draws.some((other) => other.driverId === driverId))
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
                        value={draw.low}
                        onChange={(event) => editDraw(draw.key, { low: event.target.value })}
                        autoComplete="off"
                        inputMode="decimal"
                        aria-label={`Low of driver ${index + 1}`}
                      />
                    </td>
                    <td>
                      <input
                        className="amount"
                        value={draw.mostLikely}
                        onChange={(event) => editDraw(draw.key, { mostLikely: event.target.value })}
                        autoComplete="off"
                        inputMode="decimal"
                        aria-label={`Most likely of driver ${index + 1}`}
                        aria-describedby="risk-most-likely-hint"
                      />
                    </td>
                    <td>
                      <input
                        className="amount"
                        value={draw.high}
                        onChange={(event) => editDraw(draw.key, { high: event.target.value })}
                        autoComplete="off"
                        inputMode="decimal"
                        aria-label={`High of driver ${index + 1}`}
                      />
                    </td>
                    <td>
                      <button type="button" aria-label={`Remove driver ${index + 1}`} onClick={() => removeDraw(index)}>
                        Remove
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <div className="actions">
              <button type="button" onClick={addDraw} disabled={form.draws.length >= MAX_DRIVERS || form.draws.length >= driverIds.length}>
                Add driver
              </button>
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
            <p id="risk-most-likely-hint" className="hint">
              Leave most likely blank for an even spread.
            </p>
          </form>
        </aside>
      </div>

      <section className="pane" aria-labelledby="simulation-results-title">
        <div className="pane-body">
          <h2 id="simulation-results-title">Results</h2>
          {run === undefined ? (
            <p className="pane-empty">{running ? "Running the simulation." : "Save or choose a simulation to run it."}</p>
          ) : null}
        </div>
        {run === undefined ? null : (
          <table aria-labelledby="simulation-results-title">
            <thead>
              <tr>
                <th scope="col">Month</th>
                <th scope="col" className="amount">
                  Base
                </th>
                <th scope="col" className="amount">
                  P10
                </th>
                <th scope="col" className="amount">
                  P50
                </th>
                <th scope="col" className="amount">
                  P90
                </th>
                <th scope="col" className="amount">
                  Mean
                </th>
                <th scope="col" className="amount">
                  Below zero
                </th>
              </tr>
            </thead>
            <tbody>
              {run.labels.map((label, at) => {
                const figures = run.months[at];
                return (
                  <tr key={label}>
                    <th scope="row">{label}</th>
                    <td className="amount">{run.base.months[at]}</td>
                    {figures === undefined ? null : <FigureCells figures={figures} />}
                  </tr>
                );
              })}
              <tr className="total-line">
                <th scope="row">Total</th>
                <td className="amount">{run.base.total}</td>
                <FigureCells figures={run.total} />
              </tr>
            </tbody>
          </table>
        )}
      </section>
    </main>
  );
}
