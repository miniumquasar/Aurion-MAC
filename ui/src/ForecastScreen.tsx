import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { DriverKind } from "./generated/DriverKind";
import type { DriverView } from "./generated/DriverView";
import type { ForecastAccount } from "./generated/ForecastAccount";
import type { ForecastMethod } from "./generated/ForecastMethod";
import type { ForecastRow } from "./generated/ForecastRow";
import type { ForecastTotals } from "./generated/ForecastTotals";
import type { ForecastView } from "./generated/ForecastView";
import type { ForecastsView } from "./generated/ForecastsView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The kernel refuses more lines than this.
const MOST_LINES = 60;

// The kernel reads the count of months as this plain text.
const MONTH_COUNTS = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16", "17", "18", "19", "20", "21", "22", "23", "24"];

// How a line is worked out as the person picks it. A fixed line takes either a
// typed amount or an amount driver; the screen offers the two as two choices.
type Way = ForecastMethod | "fixed_driver";

const WAYS: { way: Way; label: string }[] = [
  { way: "fixed", label: "Fixed amount" },
  { way: "fixed_driver", label: "Fixed, from a driver" },
  { way: "growth", label: "Growth" },
  { way: "percent_of", label: "Percent of a line" },
];

// The kind of driver a way reads; a typed amount reads none.
function kindOf(way: Way): DriverKind | undefined {
  if (way === "fixed") {
    return undefined;
  }
  return way === "fixed_driver" ? "amount" : "percent";
}

// The current drivers and forecasts, read on activation and again when asked.
function useForecasts(active: boolean) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [view, setView] = useState<ForecastsView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const load = useCallback(async () => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "list_forecasts", args: {} }, "forecasts");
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

function accountLabel(account: ForecastAccount): string {
  return `${account.code} ${account.name}`;
}

export function driverLabel(driver: DriverView): string {
  return driver.kind === "percent" ? `${driver.name}, ${driver.value}%` : `${driver.name}, ${driver.value}`;
}

// A forecast line as the person types it; the key only tells the rows apart.
type Line = { key: string; accountId: string; way: Way; amount: string; driverId: string; baseAccountId: string };

function blankLine(): Line {
  return { key: crypto.randomUUID(), accountId: "", way: "fixed", amount: "", driverId: "", baseAccountId: "" };
}

type ForecastForm = {
  forecastId: string | null;
  version: number | undefined;
  name: string;
  startMonth: string;
  months: string;
  lines: Line[];
};

function freshForecast(): ForecastForm {
  return { forecastId: null, version: undefined, name: "", startMonth: "", months: "12", lines: [blankLine()] };
}

function forecastFormOf(forecast: ForecastView): ForecastForm {
  return {
    forecastId: forecast.forecast_id,
    version: forecast.version,
    name: forecast.name,
    startMonth: forecast.start_month,
    months: forecast.months,
    lines: forecast.lines.map((line) => ({
      key: crypto.randomUUID(),
      accountId: line.account_id,
      way: line.method === "fixed" && line.driver_id !== null ? "fixed_driver" : line.method,
      amount: line.amount ?? "",
      driverId: line.driver_id ?? "",
      baseAccountId: line.base_account_id ?? "",
    })),
  };
}

function ProjectionRows({ rows, labels }: { rows: ForecastRow[]; labels: string[] }) {
  return (
    <>
      {rows.map((row) => (
        <tr key={row.account_id}>
          <td>{row.code}</td>
          <th scope="row">{row.name}</th>
          {labels.map((label, at) => (
            <td key={label} className="amount">
              {row.months[at]}
            </td>
          ))}
          <td className="amount">{row.total}</td>
        </tr>
      ))}
    </>
  );
}

function TotalRow({ title, totals, labels }: { title: string; totals: ForecastTotals; labels: string[] }) {
  return (
    <tr className="total-line">
      <th scope="row" colSpan={2}>
        {title}
      </th>
      {labels.map((label, at) => (
        <td key={label} className="amount">
          {totals.months[at]}
        </td>
      ))}
      <td className="amount">{totals.total}</td>
    </tr>
  );
}

// The Rolling forecast screen: each forecast's lines, and the kernel's
// projection of the saved version from last month's actuals and the current
// drivers. A save adds a version. Nothing here posts or drafts. Every figure
// is the kernel's text; the screen computes none of them.
export function ForecastScreen({ active, titleId }: ScreenProps) {
  const { view, notice, setNotice, load } = useForecasts(active);
  const [form, setForm] = useState<ForecastForm>(freshForecast);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const focusTarget = useRef<string | undefined>(undefined);

  useEffect(() => {
    if (focusTarget.current !== undefined) {
      document.getElementById(focusTarget.current)?.focus();
      focusTarget.current = undefined;
    }
  });

  const edit = (changes: Partial<ForecastForm>) => setForm((current) => ({ ...current, ...changes }));

  const editLine = (key: string, changes: Partial<Line>) =>
    setForm((current) => ({
      ...current,
      lines: current.lines.map((line) => (line.key === key ? { ...line, ...changes } : line)),
    }));

  // A percent-of line names its base by account, so it follows the base line's account.
  const setAccount = (changed: Line, accountId: string) =>
    setForm((current) => ({
      ...current,
      lines: current.lines.map((line) => {
        if (line.key === changed.key) {
          return { ...line, accountId };
        }
        return changed.accountId !== "" && line.baseAccountId === changed.accountId ? { ...line, baseAccountId: accountId } : line;
      }),
    }));

  // A new way reads another kind of driver, and only a percent-of line has a base.
  // A line that becomes percent-of can no longer be another line's base.
  const setWay = (changed: Line, way: Way) =>
    setForm((current) => ({
      ...current,
      lines: current.lines.map((line) => {
        if (line.key === changed.key) {
          return { ...line, way, driverId: "", baseAccountId: "" };
        }
        return way === "percent_of" && changed.accountId !== "" && line.baseAccountId === changed.accountId ? { ...line, baseAccountId: "" } : line;
      }),
    }));

  const addLine = () => {
    const line = blankLine();
    focusTarget.current = `forecast-account-${line.key}`;
    setForm((current) => ({ ...current, lines: [...current.lines, line] }));
  };

  // Focus goes to the line that takes the removed one's place, or to the
  // Name field when no line is left: never to the page body.
  const removeLine = (index: number) => {
    const removed = form.lines[index];
    if (removed === undefined) {
      return;
    }
    const neighbour = form.lines[index + 1] ?? form.lines[index - 1];
    focusTarget.current = neighbour === undefined ? "forecast-name" : `forecast-account-${neighbour.key}`;
    setForm((current) => ({
      ...current,
      lines: current.lines
        .filter((line) => line.key !== removed.key)
        .map((line) => (removed.accountId !== "" && line.baseAccountId === removed.accountId ? { ...line, baseAccountId: "" } : line)),
    }));
  };

  const incomplete =
    form.name.trim() === "" ||
    form.startMonth.trim() === "" ||
    form.lines.length === 0 ||
    form.lines.some(
      (line) =>
        line.accountId === "" ||
        (line.way === "fixed" ? line.amount.trim() === "" : line.driverId === "") ||
        (line.way === "percent_of" && line.baseAccountId === ""),
    );

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (incomplete || inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send(
        {
          command: "save_forecast",
          args: {
            forecast_id: form.forecastId,
            name: form.name,
            start_month: form.startMonth.trim(),
            months: form.months,
            // A field the line's method does not use is null: the kernel refuses an empty one.
            lines: form.lines.map((line) => ({
              account_id: line.accountId,
              method: line.way === "fixed_driver" ? "fixed" : line.way,
              amount: line.way === "fixed" ? line.amount : null,
              driver_id: line.way === "fixed" ? null : line.driverId,
              base_account_id: line.way === "percent_of" ? line.baseAccountId : null,
            })),
          },
        },
        "forecast_saved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.forecastId !== null && reply.value.version === form.version;
      setForm(forecastFormOf(reply.value));
      setNotice({
        kind: "done",
        text: unchanged
          ? `Nothing changed; ${reply.value.name} stays at version ${reply.value.version}.`
          : `Saved ${reply.value.name}, version ${reply.value.version}. Nothing is posted.`,
      });
      await load();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const startNew = () => {
    setForm(freshForecast());
    document.getElementById("forecast-name")?.focus();
  };

  const choose = (forecast: ForecastView) => {
    setForm(forecastFormOf(forecast));
    setNotice({ kind: "done", text: `Loaded ${forecast.name} into the form.` });
    document.getElementById("forecast-name")?.focus();
  };

  const forecasts = view?.forecasts ?? [];
  const accounts = view?.accounts ?? [];
  const drivers = view?.drivers ?? [];
  const incomeAccounts = accounts.filter((account) => account.income);
  const expenseAccounts = accounts.filter((account) => !account.income);
  // The kernel lists active accounts only; a saved line may name one deactivated since.
  const isListed = (accountId: string) => accounts.some((account) => account.account_id === accountId);
  const labelOfAccount = (accountId: string) => {
    const account = accounts.find((candidate) => candidate.account_id === accountId);
    return account === undefined ? `${accountId} (inactive)` : accountLabel(account);
  };
  // The projection is of the saved version, not of what is typed.
  const chosen = forecasts.find((forecast) => forecast.forecast_id === form.forecastId);
  const projection = chosen?.projection ?? null;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Rolling forecast
        </h1>
        <button type="button" className="primary" onClick={startNew}>
          New forecast
        </button>
      </header>
      <p className="summary">A forecast is held beside the books, never posted.</p>
      <Notices notice={notice} />

      {chosen === undefined || projection === null ? null : (
        <dl className="stats" aria-label={`The projection of ${chosen.name}, version ${chosen.version}`}>
          <div className="stat">
            <dt>Income</dt>
            <dd>{projection.income.total}</dd>
          </div>
          <div className="stat">
            <dt>Expenses</dt>
            <dd>{projection.expenses.total}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Result</dt>
            <dd>{projection.result.total}</dd>
          </div>
          <div className="stat">
            <dt>Grown from</dt>
            <dd className="stat-words">{projection.base_month}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="forecasts-title">
          <div className="pane-body">
            <h2 id="forecasts-title">
              Forecasts <span className="count">{forecasts.length}</span>
            </h2>
            {view !== undefined && forecasts.length === 0 ? (
              <p className="pane-empty">No forecasts yet. Write the first one in the form.</p>
            ) : null}
          </div>
          {forecasts.length === 0 ? null : (
            <table aria-labelledby="forecasts-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Start</th>
                  <th scope="col">Months</th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {forecasts.map((forecast) => (
                  <tr
                    key={forecast.forecast_id}
                    tabIndex={0}
                    className={forecast.forecast_id === form.forecastId ? "row-action row-current" : "row-action"}
                    aria-label={`Forecast ${forecast.name}: from ${forecast.start_month} for ${forecast.months} months, version ${forecast.version}. Press Enter to load it into the form and show its projection.`}
                    onClick={() => choose(forecast)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        choose(forecast);
                      }
                    }}
                  >
                    <th scope="row">{forecast.name}</th>
                    <td>{forecast.start_month}</td>
                    <td>{forecast.months}</td>
                    <td>{forecast.version}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The forecast in the form">
          <form className="pane-body" onSubmit={(event) => void save(event)} aria-labelledby="forecast-form-title">
            <h2 id="forecast-form-title">
              {form.forecastId === null ? "New forecast" : form.name}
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
                <input id="forecast-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
              </label>
              <label>
                Start month
                <input
                  value={form.startMonth}
                  onChange={(event) => edit({ startMonth: event.target.value })}
                  placeholder="YYYY-MM"
                  autoComplete="off"
                  inputMode="numeric"
                  required
                />
              </label>
              <label>
                Months
                <select value={form.months} onChange={(event) => edit({ months: event.target.value })}>
                  {MONTH_COUNTS.map((count) => (
                    <option key={count} value={count}>
                      {count}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            <table className="grid" aria-label="Forecast lines">
              <thead>
                <tr>
                  <th scope="col">Account</th>
                  <th scope="col">Method</th>
                  <th scope="col">Amount or driver</th>
                  <th scope="col">Of line</th>
                  <th scope="col">
                    <span className="visually-hidden">Remove</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {form.lines.map((line, index) => {
                  const kind = kindOf(line.way);
                  const bases = form.lines.filter((other) => other.key !== line.key && other.accountId !== "" && other.way !== "percent_of");
                  return (
                    <tr key={line.key}>
                      <td>
                        <select
                          id={`forecast-account-${line.key}`}
                          value={line.accountId}
                          onChange={(event) => setAccount(line, event.target.value)}
                          aria-label={`Account of line ${index + 1}`}
                        >
                          <option value="">Choose an account</option>
                          {line.accountId === "" || isListed(line.accountId) ? null : (
                            <option value={line.accountId}>{labelOfAccount(line.accountId)}</option>
                          )}
                          <optgroup label="Income">
                            {incomeAccounts.map((account) => (
                              <option key={account.account_id} value={account.account_id}>
                                {accountLabel(account)}
                              </option>
                            ))}
                          </optgroup>
                          <optgroup label="Expenses">
                            {expenseAccounts.map((account) => (
                              <option key={account.account_id} value={account.account_id}>
                                {accountLabel(account)}
                              </option>
                            ))}
                          </optgroup>
                        </select>
                      </td>
                      <td>
                        <select value={line.way} onChange={(event) => setWay(line, event.target.value as Way)} aria-label={`Method of line ${index + 1}`}>
                          {WAYS.map((choice) => (
                            <option key={choice.way} value={choice.way}>
                              {choice.label}
                            </option>
                          ))}
                        </select>
                      </td>
                      <td>
                        {kind === undefined ? (
                          <input
                            className="amount"
                            value={line.amount}
                            onChange={(event) => editLine(line.key, { amount: event.target.value })}
                            autoComplete="off"
                            inputMode="decimal"
                            aria-label={`Amount of line ${index + 1}`}
                          />
                        ) : (
                          <select
                            value={line.driverId}
                            onChange={(event) => editLine(line.key, { driverId: event.target.value })}
                            aria-label={`${kind === "percent" ? "Percent" : "Amount"} driver of line ${index + 1}`}
                          >
                            <option value="">Choose a driver</option>
                            {drivers
                              .filter((driver) => driver.kind === kind)
                              .map((driver) => (
                                <option key={driver.driver_id} value={driver.driver_id}>
                                  {driverLabel(driver)}
                                </option>
                              ))}
                          </select>
                        )}
                      </td>
                      <td>
                        {line.way === "percent_of" ? (
                          <select
                            value={line.baseAccountId}
                            onChange={(event) => editLine(line.key, { baseAccountId: event.target.value })}
                            aria-label={`The line that line ${index + 1} is a percent of`}
                          >
                            <option value="">Choose a line</option>
                            {bases.map((base) => (
                              <option key={base.key} value={base.accountId}>
                                {labelOfAccount(base.accountId)}
                              </option>
                            ))}
                          </select>
                        ) : null}
                      </td>
                      <td>
                        <button type="button" aria-label={`Remove line ${index + 1}`} onClick={() => removeLine(index)}>
                          Remove
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            <p className="hint">Growth starts from the account's actual in the month before the start month.</p>
            <div className="actions">
              <button type="button" onClick={addLine} disabled={form.lines.length >= MOST_LINES}>
                Add line
              </button>
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
          </form>
          {chosen === undefined ? null : (
            <>
              <div className="pane-body">
                <h2 id="forecast-projection-title">
                  Projection <span className="count">{chosen.version}</span>
                </h2>
                {projection === null ? <p className="pane-empty">This forecast cannot be projected.</p> : null}
              </div>
              {projection === null ? null : (
                <table aria-labelledby="forecast-projection-title">
                  <thead>
                    <tr>
                      <th scope="col">Code</th>
                      <th scope="col">Account</th>
                      {projection.labels.map((label) => (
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
                    <ProjectionRows rows={projection.rows.filter((row) => row.income)} labels={projection.labels} />
                    <TotalRow title="Total income" totals={projection.income} labels={projection.labels} />
                    <ProjectionRows rows={projection.rows.filter((row) => !row.income)} labels={projection.labels} />
                    <TotalRow title="Total expenses" totals={projection.expenses} labels={projection.labels} />
                    <TotalRow title="Result" totals={projection.result} labels={projection.labels} />
                  </tbody>
                </table>
              )}
            </>
          )}
        </aside>
      </div>
    </main>
  );
}

// A driver as the person types it; the value is text the kernel reads.
type DriverForm = {
  driverId: string | null;
  version: number | undefined;
  name: string;
  kind: DriverKind;
  value: string;
  source: string;
  asOf: string;
};

function freshDriver(): DriverForm {
  return { driverId: null, version: undefined, name: "", kind: "percent", value: "", source: "", asOf: "" };
}

function driverFormOf(driver: DriverView): DriverForm {
  return {
    driverId: driver.driver_id,
    version: driver.version,
    name: driver.name,
    kind: driver.kind,
    value: driver.value,
    source: driver.source,
    asOf: driver.as_of,
  };
}

// The Drivers screen: the named values forecasts are built from, each with
// its source and the date it is as of. A save adds a version; a forecast reads
// each driver's latest. Nothing here posts or drafts.
export function DriversScreen({ active, titleId }: ScreenProps) {
  const { view, notice, setNotice, load } = useForecasts(active);
  const [form, setForm] = useState<DriverForm>(freshDriver);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const edit = (changes: Partial<DriverForm>) => setForm((current) => ({ ...current, ...changes }));

  const incomplete = form.name.trim() === "" || form.value.trim() === "" || form.source.trim() === "" || form.asOf.trim() === "";

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (incomplete || inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send(
        {
          command: "save_driver",
          args: {
            driver_id: form.driverId,
            name: form.name,
            kind: form.kind,
            value: form.value,
            source: form.source,
            as_of: form.asOf,
          },
        },
        "driver_saved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.driverId !== null && reply.value.version === form.version;
      setForm(driverFormOf(reply.value));
      setNotice({
        kind: "done",
        text: unchanged
          ? `Nothing changed; ${reply.value.name} stays at version ${reply.value.version}.`
          : `Saved ${reply.value.name}, version ${reply.value.version}.`,
      });
      await load();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const startNew = () => {
    setForm(freshDriver());
    document.getElementById("driver-name")?.focus();
  };

  const choose = (driver: DriverView) => {
    setForm(driverFormOf(driver));
    setNotice({ kind: "done", text: `Loaded ${driver.name} into the form.` });
    document.getElementById("driver-name")?.focus();
  };

  const drivers = view?.drivers ?? [];

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Drivers
        </h1>
        <button type="button" className="primary" onClick={startNew}>
          New driver
        </button>
      </header>
      <p className="summary">A driver is a named value a forecast is built from, with its source and date.</p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-labelledby="drivers-title">
          <div className="pane-body">
            <h2 id="drivers-title">
              Drivers <span className="count">{drivers.length}</span>
            </h2>
            {view !== undefined && drivers.length === 0 ? (
              <p className="pane-empty">No drivers yet. Record the first one in the form.</p>
            ) : null}
          </div>
          {drivers.length === 0 ? null : (
            <table aria-labelledby="drivers-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Kind</th>
                  <th scope="col" className="amount">
                    Value
                  </th>
                  <th scope="col">Source</th>
                  <th scope="col">As of</th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {drivers.map((driver) => (
                  <tr
                    key={driver.driver_id}
                    tabIndex={0}
                    className={driver.driver_id === form.driverId ? "row-action row-current" : "row-action"}
                    aria-label={`Driver ${driverLabel(driver)}, from ${driver.source} as of ${driver.as_of}, version ${driver.version}. Press Enter to load it into the form.`}
                    onClick={() => choose(driver)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        choose(driver);
                      }
                    }}
                  >
                    <th scope="row">{driver.name}</th>
                    <td>{driver.kind === "percent" ? "Percent" : "Amount"}</td>
                    <td className="amount">{driver.value}</td>
                    <td>{driver.source}</td>
                    <td>{driver.as_of}</td>
                    <td>{driver.version}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The driver in the form">
          <form className="pane-body" onSubmit={(event) => void save(event)} aria-labelledby="driver-form-title">
            <h2 id="driver-form-title">
              {form.driverId === null ? "New driver" : form.name}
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
                <input id="driver-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
              </label>
              <label>
                Kind
                <select
                  value={form.kind}
                  onChange={(event) => edit({ kind: event.target.value as DriverKind })}
                  disabled={form.driverId !== null}
                  aria-describedby="driver-kind-hint"
                >
                  <option value="percent">Percent</option>
                  <option value="amount">Amount</option>
                </select>
              </label>
              <label>
                {form.kind === "percent" ? "Value %" : "Value"}
                <input
                  className="amount"
                  value={form.value}
                  onChange={(event) => edit({ value: event.target.value })}
                  autoComplete="off"
                  inputMode="decimal"
                  required
                />
              </label>
              <p id="driver-kind-hint" className="hint">
                A driver keeps the kind it was first saved with.
              </p>
              <label className="wide">
                Source
                <input value={form.source} onChange={(event) => edit({ source: event.target.value })} autoComplete="off" required />
              </label>
              <label>
                As of
                <input placeholder="YYYY-MM-DD" autoComplete="off" value={form.asOf} onChange={(event) => edit({ asOf: event.target.value })} required />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
