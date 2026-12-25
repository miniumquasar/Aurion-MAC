import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { FxRateRecord } from "./generated/FxRateRecord";
import type { LaterFeatures } from "./generated/LaterFeatures";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Form = { currency: string; date: string; purpose: string; rate: string; publisher: string };

const EMPTY_FORM: Form = { currency: "", date: "", purpose: "book", rate: "", publisher: "" };

// The Exchange rates screen (the multi-currency gate): the rates the book is
// translated at, newest first, and a form that records one. A rate is never
// changed or deleted; a correction is a rate for the same currency on a later date.
export function FxRatesScreen({ active, titleId }: ScreenProps) {
  const [rates, setRates] = useState<FxRateRecord[]>([]);
  const [form, setForm] = useState<Form>(EMPTY_FORM);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const [answers, setAnswers] = useState<LaterFeatures | null>(null);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_fx_rates", args: {} }, "fx_rate_list");
    if (reply.ok) {
      setRates(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code });
    }
    const switches = await send({ command: "later_features", args: {} }, "later_features");
    if (switches.ok) {
      setAnswers(switches.value);
    }
  }, []);

  // The Owner turns the multi-currency later feature on or off.
  const toggle = async () => {
    if (answers === null || inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    const next = { multi_currency: !answers.multi_currency };
    const reply = await send(
      { command: "save_vault_setting", args: { change: { kind: "later_feature", feature: "multi_currency", enabled: next.multi_currency, port: null } } },
      "master_data_receipt",
    );
    if (reply.ok) {
      setNotice({ kind: "done", text: `Multi-currency is now ${next.multi_currency ? "on" : "off"}.` });
      await reload();
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
    inFlight.current = false;
    setBusy(false);
  };

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const edit = (changes: Partial<Form>) => setForm((current) => ({ ...current, ...changes }));

  const onSubmit = async (event: FormEvent) => {
    event.preventDefault();
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    const reply = await send(
      { command: "record_fx_rate", args: { ...form, currency: form.currency.trim().toUpperCase() } },
      "master_data_receipt",
    );
    if (reply.ok) {
      setNotice({ kind: "done", text: `Recorded the ${form.purpose} rate for ${form.currency.toUpperCase()} on ${form.date}.` });
      setForm({ ...EMPTY_FORM, purpose: form.purpose, publisher: form.publisher });
      await reload();
    } else {
      setNotice({ kind: "refused", code: reply.code });
    }
    inFlight.current = false;
    setBusy(false);
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Exchange rates
        </h1>
      </header>
      <p className="summary">
        A rate is the base-currency amount for one unit of the currency, typed as a decimal. A document in a
        foreign currency is translated at the newest book rate dated on or before it. A rate is never changed:
        record a new one instead.
      </p>
      {answers === null ? null : (
        <p className="summary">
          Multi-currency is {answers.multi_currency ? "on" : "off"} for this vault.
          {answers.multi_currency ? "" : " Exchange differences cannot be posted until it is on."}{" "}
          <button type="button" id="fx-multi-currency-toggle" disabled={busy} onClick={() => void toggle()}>
            {answers.multi_currency ? "Turn multi-currency off" : "Turn multi-currency on"}
          </button>
        </p>
      )}
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-labelledby="fx-rates-title">
          <div className="pane-body">
            <h2 id="fx-rates-title">
              Rates <span className="count">{rates.length}</span>
            </h2>
            {rates.length === 0 ? <p className="pane-empty">No rates yet.</p> : null}
          </div>
          {rates.length === 0 ? null : (
            <table aria-labelledby="fx-rates-title">
              <thead>
                <tr>
                  <th scope="col">Date</th>
                  <th scope="col">Currency</th>
                  <th scope="col">Purpose</th>
                  <th scope="col">Rate</th>
                  <th scope="col">Publisher</th>
                </tr>
              </thead>
              <tbody>
                {rates.map((rate) => (
                  <tr key={rate.rate_id}>
                    <th scope="row">{rate.date}</th>
                    <td>{rate.currency}</td>
                    <td>{rate.purpose === "book" ? "Book" : "Tax"}</td>
                    <td>{rate.rate}</td>
                    <td>{rate.publisher}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="Record a rate">
          <form className="pane-body" onSubmit={(event) => void onSubmit(event)} aria-labelledby="fx-rate-form-title">
            <h2 id="fx-rate-form-title">Record a rate</h2>
            <div className="fields">
              <label>
                Currency
                <input
                  id="fx-rate-currency"
                  value={form.currency}
                  onChange={(event) => edit({ currency: event.target.value })}
                  autoComplete="off"
                  placeholder="USD"
                  maxLength={3}
                  required
                />
              </label>
              <label>
                Date
                <input type="date" value={form.date} onChange={(event) => edit({ date: event.target.value })} required />
              </label>
              <label>
                Purpose
                <select value={form.purpose} onChange={(event) => edit({ purpose: event.target.value })}>
                  <option value="book">Book (the books are translated at it)</option>
                  <option value="tax">Tax (a tax amount is translated at it)</option>
                </select>
              </label>
              <label>
                Rate
                <input
                  value={form.rate}
                  onChange={(event) => edit({ rate: event.target.value })}
                  autoComplete="off"
                  placeholder="0.79"
                  required
                />
              </label>
              <label>
                Publisher
                <input
                  value={form.publisher}
                  onChange={(event) => edit({ publisher: event.target.value })}
                  autoComplete="off"
                  required
                />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy}>
                Record rate
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
