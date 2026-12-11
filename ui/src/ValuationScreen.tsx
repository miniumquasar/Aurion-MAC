import { Fragment, useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { FigureTable } from "./CapitalReturnsScreen";
import { send, today } from "./channel";
import type { FlowSource } from "./generated/FlowSource";
import type { NetDebtSource } from "./generated/NetDebtSource";
import type { RateSource } from "./generated/RateSource";
import type { ValuationMethodView } from "./generated/ValuationMethodView";
import type { ValuationMetric } from "./generated/ValuationMetric";
import type { ValuationRecord } from "./generated/ValuationRecord";
import type { ValuationView } from "./generated/ValuationView";
import type { ValuationsView } from "./generated/ValuationsView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The kernel refuses more typed years than this.
const MOST_YEARS = 10;

// A valuation as the person types it: every amount, rate and multiple is text the kernel reads.
type Form = {
  valuationId: string | null;
  version: number | undefined;
  name: string;
  asAt: string;
  netDebtSource: NetDebtSource;
  netDebt: string;
  useDcf: boolean;
  flowSource: FlowSource;
  forecastId: string;
  forecastVersion: string;
  flows: string[];
  rateSource: RateSource;
  rate: string;
  rateSpread: string;
  terminalGrowth: string;
  useMultiple: boolean;
  metric: ValuationMetric;
  low: string;
  high: string;
};

function freshForm(): Form {
  return {
    valuationId: null,
    version: undefined,
    name: "",
    asAt: today(),
    netDebtSource: "treasury",
    netDebt: "",
    useDcf: true,
    flowSource: "forecast",
    forecastId: "",
    forecastVersion: "",
    flows: [""],
    rateSource: "wacc",
    rate: "",
    rateSpread: "",
    terminalGrowth: "",
    useMultiple: false,
    metric: "revenue",
    low: "",
    high: "",
  };
}

function formOf(record: ValuationRecord): Form {
  const blank = freshForm();
  const { dcf, multiple } = record;
  return {
    ...blank,
    valuationId: record.valuation_id,
    version: record.version,
    name: record.name,
    asAt: record.as_at,
    netDebtSource: record.net_debt_source,
    netDebt: record.net_debt ?? "",
    ...(dcf === null
      ? { useDcf: false }
      : {
          useDcf: true,
          flowSource: dcf.flow_source,
          forecastId: dcf.forecast_id ?? "",
          forecastVersion: dcf.forecast_version ?? "",
          flows: dcf.flows.length === 0 ? [""] : dcf.flows,
          rateSource: dcf.rate_source,
          rate: dcf.rate ?? "",
          rateSpread: dcf.rate_spread,
          terminalGrowth: dcf.terminal_growth,
        }),
    ...(multiple === null ? { useMultiple: false } : { useMultiple: true, metric: multiple.metric, low: multiple.low, high: multiple.high }),
  };
}

// A forecast version as one select value: the kernel names it by two decimal texts.
function versionKey(forecastId: string, version: string): string {
  return forecastId === "" ? "" : `${forecastId}:${version}`;
}

function MethodRow({ method, total }: { method: ValuationMethodView; total: boolean }) {
  return (
    <tr className={total ? "total-line" : undefined}>
      <th scope="row">{method.method}</th>
      <td className="amount">{method.low ?? "n/a"}</td>
      <td className="amount">{method.central ?? "n/a"}</td>
      <td className="amount">{method.high ?? "n/a"}</td>
      <td>{method.sentence}</td>
    </tr>
  );
}

// The Valuation screen: a valuation names its date, its net debt and the
// methods it uses, each with its assumptions. A save adds a version. The
// range is the kernel's reading of the saved version. Nothing here posts or
// drafts, and every figure is the kernel's text; the screen computes none.
export function ValuationScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [view, setView] = useState<ValuationsView | undefined>(undefined);
  const [form, setForm] = useState<Form>(freshForm);
  const [range, setRange] = useState<ValuationView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the range requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_valuations", args: {} }, "valuations");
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

  const read = async (valuationId: string) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "valuation_range", args: { valuation_id: valuationId } }, "valuation_range");
    if (turn !== asked.current) {
      return;
    }
    if (reply.ok) {
      setRange(reply.value);
    } else {
      setRange(undefined);
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
  };

  const edit = (changes: Partial<Form>) => setForm((current) => ({ ...current, ...changes }));

  const incomplete = form.name.trim() === "" || form.asAt.trim() === "" || (!form.useDcf && !form.useMultiple);

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (incomplete || inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const fromForecast = form.flowSource === "forecast";
      const reply = await send(
        {
          command: "save_valuation",
          args: {
            valuation_id: form.valuationId,
            name: form.name,
            as_at: form.asAt,
            net_debt_source: form.netDebtSource,
            // A part the chosen source does not use is sent empty, or the kernel refuses the save.
            net_debt: form.netDebtSource === "typed" ? form.netDebt : null,
            dcf: form.useDcf
              ? {
                  flow_source: form.flowSource,
                  forecast_id: fromForecast ? form.forecastId : null,
                  forecast_version: fromForecast ? form.forecastVersion : null,
                  flows: fromForecast ? [] : form.flows,
                  rate_source: form.rateSource,
                  rate: form.rateSource === "typed" ? form.rate : null,
                  rate_spread: form.rateSpread,
                  terminal_growth: form.terminalGrowth,
                }
              : null,
            multiple: form.useMultiple ? { metric: form.metric, low: form.low, high: form.high } : null,
          },
        },
        "valuation_saved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.valuationId !== null && reply.value.version === form.version;
      setForm(formOf(reply.value));
      setNotice({
        kind: "done",
        text: unchanged
          ? `Nothing changed; ${reply.value.name} stays at version ${reply.value.version}.`
          : `Saved version ${reply.value.version}. Nothing is posted.`,
      });
      await Promise.all([reload(), read(reply.value.valuation_id)]);
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const startNew = () => {
    // A range still on its way belongs to the valuation that was in the form.
    asked.current = asked.current + 1;
    setForm(freshForm());
    setRange(undefined);
    document.getElementById("valuation-name")?.focus();
  };

  const choose = (valuation: ValuationRecord) => {
    setForm(formOf(valuation));
    setNotice({ kind: "done", text: `Loaded ${valuation.name} into the form.` });
    void read(valuation.valuation_id);
  };

  const valuations = view?.valuations ?? [];
  const forecasts = view?.forecasts ?? [];

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Valuation
        </h1>
      </header>
      <p className="summary">Values by method, each with its assumption. Nothing is posted.</p>
      <Notices notice={notice} />

      {range === undefined ? null : (
        <dl className="stats" aria-label={`The range of ${range.valuation.name}, version ${range.valuation.version}, in ${range.currency}`}>
          <div className="stat">
            <dt>As at</dt>
            <dd>{range.valuation.as_at}</dd>
          </div>
          <div className="stat">
            <dt>Net debt</dt>
            <dd>{range.net_debt.value}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Lowest</dt>
            <dd>{range.overall.low ?? "n/a"}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Highest</dt>
            <dd>{range.overall.high ?? "n/a"}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="valuations-title">
          <div className="pane-body">
            <h2 id="valuations-title">
              Valuations <span className="count">{valuations.length}</span>
            </h2>
            {view !== undefined && valuations.length === 0 ? (
              <p className="pane-empty">No valuations yet. Write the first one in the form.</p>
            ) : null}
            <div className="actions">
              <button type="button" onClick={startNew}>
                New valuation
              </button>
            </div>
          </div>
          {valuations.length === 0 ? null : (
            <table aria-labelledby="valuations-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">As at</th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {valuations.map((valuation) => (
                  <tr
                    key={valuation.valuation_id}
                    tabIndex={0}
                    className={valuation.valuation_id === form.valuationId ? "row-action row-current" : "row-action"}
                    aria-label={`Valuation ${valuation.name} as at ${valuation.as_at}, version ${valuation.version}. Press Enter to load it into the form and show its range.`}
                    onClick={() => choose(valuation)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        choose(valuation);
                      }
                    }}
                  >
                    <th scope="row">{valuation.name}</th>
                    <td>{valuation.as_at}</td>
                    <td>
                      <span className="count">{valuation.version}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The valuation in the form">
          <form className="pane-body" onSubmit={(event) => void save(event)} aria-labelledby="valuation-form-title">
            <h2 id="valuation-form-title">{form.valuationId === null ? "New valuation" : form.name}</h2>
            <div className="fields">
              <label className="wide">
                Name
                <input id="valuation-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
              </label>
              <label>
                As at
                <input
                  value={form.asAt}
                  onChange={(event) => edit({ asAt: event.target.value })}
                  placeholder="YYYY-MM-DD"
                  autoComplete="off"
                  inputMode="numeric"
                  required
                />
              </label>
              <label>
                Net debt
                <select value={form.netDebtSource} onChange={(event) => edit({ netDebtSource: event.target.value === "typed" ? "typed" : "treasury" })}>
                  <option value="treasury">Drawn facilities less cash</option>
                  <option value="typed">Typed</option>
                </select>
              </label>
              {form.netDebtSource === "typed" ? (
                <label>
                  Net debt amount
                  <input
                    className="amount"
                    value={form.netDebt}
                    onChange={(event) => edit({ netDebt: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    aria-describedby="valuation-net-debt-hint"
                    required
                  />
                </label>
              ) : null}
              {form.netDebtSource === "typed" ? (
                <p id="valuation-net-debt-hint" className="hint">
                  Below nil for net cash.
                </p>
              ) : null}
            </div>

            <fieldset>
              <legend>Discounted cash flow</legend>
              <div className="fields">
                <label className="inline">
                  <input type="checkbox" checked={form.useDcf} onChange={(event) => edit({ useDcf: event.target.checked })} />
                  Use
                </label>
                {form.useDcf ? (
                  <>
                    <label>
                      Cash flows
                      <select value={form.flowSource} onChange={(event) => edit({ flowSource: event.target.value === "typed" ? "typed" : "forecast" })}>
                        <option value="forecast">From a forecast</option>
                        <option value="typed">Typed</option>
                      </select>
                    </label>
                    {form.flowSource === "forecast" ? (
                      <label className="wide">
                        Forecast version
                        <select
                          value={versionKey(form.forecastId, form.forecastVersion)}
                          onChange={(event) => {
                            const ref = forecasts.find((candidate) => versionKey(candidate.forecast_id, candidate.version) === event.target.value);
                            edit({ forecastId: ref?.forecast_id ?? "", forecastVersion: ref?.version ?? "" });
                          }}
                          aria-describedby="valuation-forecast-hint"
                          required
                        >
                          <option value="">Choose a forecast version</option>
                          {forecasts.map((candidate) => {
                            const key = versionKey(candidate.forecast_id, candidate.version);
                            return (
                              <option key={key} value={key}>
                                {candidate.name}, version {candidate.version}, {candidate.months} months from {candidate.start_month}
                              </option>
                            );
                          })}
                        </select>
                      </label>
                    ) : null}
                    {form.flowSource === "forecast" ? (
                      <p id="valuation-forecast-hint" className="hint">
                        {forecasts.length === 0
                          ? "No forecast of 12 or 24 months yet."
                          : "The Result of each twelve months is taken as the free cash flow of a year."}
                      </p>
                    ) : null}
                    <label>
                      Discount rate
                      <select value={form.rateSource} onChange={(event) => edit({ rateSource: event.target.value === "typed" ? "typed" : "wacc" })}>
                        <option value="wacc">WACC at the date</option>
                        <option value="typed">Typed</option>
                      </select>
                    </label>
                    {form.rateSource === "typed" ? (
                      <label>
                        Discount rate %
                        <input
                          className="amount"
                          value={form.rate}
                          onChange={(event) => edit({ rate: event.target.value })}
                          autoComplete="off"
                          inputMode="decimal"
                          required
                        />
                      </label>
                    ) : null}
                    <label>
                      Rate either side %
                      <input
                        className="amount"
                        value={form.rateSpread}
                        onChange={(event) => edit({ rateSpread: event.target.value })}
                        autoComplete="off"
                        inputMode="decimal"
                        required
                      />
                    </label>
                    <label>
                      Terminal growth %
                      <input
                        className="amount"
                        value={form.terminalGrowth}
                        onChange={(event) => edit({ terminalGrowth: event.target.value })}
                        autoComplete="off"
                        inputMode="decimal"
                        required
                      />
                    </label>
                  </>
                ) : null}
              </div>
              {form.useDcf && form.flowSource === "typed" ? (
                <>
                  <table aria-label="Cash flow of each year">
                    <thead>
                      <tr>
                        <th scope="col">Year</th>
                        <th scope="col" className="amount">
                          Amount
                        </th>
                        <th scope="col">
                          <span className="visually-hidden">Remove</span>
                        </th>
                      </tr>
                    </thead>
                    <tbody>
                      {form.flows.map((flow, index) => (
                        // The year is the row's place, so the place is its key.
                        <tr key={index}>
                          <th scope="row">{index + 1}</th>
                          <td className="amount">
                            <input
                              className="amount"
                              value={flow}
                              onChange={(event) => edit({ flows: form.flows.map((old, at) => (at === index ? event.target.value : old)) })}
                              autoComplete="off"
                              inputMode="decimal"
                              aria-label={`Cash flow of year ${index + 1}`}
                              required
                            />
                          </td>
                          <td>
                            {form.flows.length === 1 ? null : (
                              <button
                                type="button"
                                aria-label={`Remove year ${index + 1}`}
                                onClick={() => edit({ flows: form.flows.filter((_, at) => at !== index) })}
                              >
                                Remove
                              </button>
                            )}
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                  <div className="actions">
                    <button type="button" onClick={() => edit({ flows: [...form.flows, ""] })} disabled={form.flows.length >= MOST_YEARS}>
                      Add year
                    </button>
                  </div>
                </>
              ) : null}
            </fieldset>

            <fieldset>
              <legend>Multiple</legend>
              <div className="fields">
                <label className="inline">
                  <input type="checkbox" checked={form.useMultiple} onChange={(event) => edit({ useMultiple: event.target.checked })} />
                  Use
                </label>
                {form.useMultiple ? (
                  <>
                    <label>
                      Metric
                      <select
                        value={form.metric}
                        onChange={(event) => edit({ metric: event.target.value === "operating_result" ? "operating_result" : "revenue" })}
                      >
                        <option value="revenue">Revenue</option>
                        <option value="operating_result">Operating result</option>
                      </select>
                    </label>
                    <label>
                      Low
                      <input
                        className="amount"
                        value={form.low}
                        onChange={(event) => edit({ low: event.target.value })}
                        autoComplete="off"
                        inputMode="decimal"
                        required
                      />
                    </label>
                    <label>
                      High
                      <input
                        className="amount"
                        value={form.high}
                        onChange={(event) => edit({ high: event.target.value })}
                        autoComplete="off"
                        inputMode="decimal"
                        required
                      />
                    </label>
                  </>
                ) : null}
              </div>
            </fieldset>

            <div className="actions">
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
          </form>
          {range === undefined ? null : (
            <div className="pane-body">
              <h2 id="valuation-range-title">
                Range at {range.valuation.as_at} <span className="count">{range.currency}</span>
              </h2>
              <table aria-labelledby="valuation-range-title">
                <thead>
                  <tr>
                    <th scope="col">Method</th>
                    <th scope="col" className="amount">
                      Low
                    </th>
                    <th scope="col" className="amount">
                      Central
                    </th>
                    <th scope="col" className="amount">
                      High
                    </th>
                    <th scope="col">Assumption</th>
                  </tr>
                </thead>
                <tbody>
                  {range.methods.map((method) => (
                    <MethodRow key={method.method} method={method} total={false} />
                  ))}
                  <MethodRow key={range.overall.method} method={range.overall} total />
                </tbody>
              </table>

              <h3 id="valuation-net-debt-title">Net debt</h3>
              <FigureTable labelledBy="valuation-net-debt-title" rows={[[range.net_debt.label, range.net_debt]]} />
              {range.methods.map((method, index) => (
                <Fragment key={method.method}>
                  <h3 id={`valuation-method-${index}-title`}>{method.method}</h3>
                  {method.lines.length === 0 ? (
                    <p className="hint">{method.sentence}</p>
                  ) : (
                    <FigureTable labelledBy={`valuation-method-${index}-title`} rows={method.lines.map((line) => [line.label, line])} />
                  )}
                </Fragment>
              ))}
            </div>
          )}
        </aside>
      </div>
    </main>
  );
}
