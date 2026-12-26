import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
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
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [revalueDate, setRevalueDate] = useState("");
  const [differenceId, setDifferenceId] = useState("");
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
    const accountReply = await send({ command: "list_accounts", args: {} }, "account_list");
    if (accountReply.ok) {
      setAccounts(accountReply.value);
    }
  }, []);

  // The Owner turns a later feature on or off: multi-currency, or period-end revaluation.
  const toggle = async (feature: "multi_currency" | "fx_revaluation", label: string, on: boolean) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    const reply = await send(
      { command: "save_vault_setting", args: { change: { kind: "later_feature", feature, enabled: !on, port: null } } },
      "master_data_receipt",
    );
    if (reply.ok) {
      setNotice({ kind: "done", text: `${label} is now ${on ? "off" : "on"}.` });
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

  // The person posts the period-end revaluation; its reversal is dated the next day.
  const revalue = async (event: FormEvent) => {
    event.preventDefault();
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    const reply = await send(
      {
        command: "post_revaluation",
        args: { date: revalueDate, difference_account: differenceId, idempotency_key: crypto.randomUUID() },
      },
      "commit_receipt",
    );
    if (reply.ok) {
      setNotice({ kind: "done", text: `Posted revaluation ${reply.value.journal_code}-${reply.value.number}, reversed the next day.` });
    } else if (reply.code === "NothingToPost") {
      setNotice({ kind: "refused", code: reply.code, detail: "No open invoice, bill or credit note in another currency moves at that date's rate." });
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
    inFlight.current = false;
    setBusy(false);
  };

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
          <button
            type="button"
            id="fx-multi-currency-toggle"
            disabled={busy}
            onClick={() => void toggle("multi_currency", "Multi-currency", answers.multi_currency)}
          >
            {answers.multi_currency ? "Turn multi-currency off" : "Turn multi-currency on"}
          </button>
        </p>
      )}
      {answers === null || !answers.multi_currency ? null : (
        <p className="summary">
          Period-end revaluation is {answers.revaluation ? "on" : "off"}. It restates open invoices, bills and credit
          notes in another currency at the closing book rate, never advances, and follows a provisional policy until
          the accounting lead confirms one.{" "}
          <button
            type="button"
            id="fx-revaluation-toggle"
            disabled={busy}
            onClick={() => void toggle("fx_revaluation", "Period-end revaluation", answers.revaluation)}
          >
            {answers.revaluation ? "Turn revaluation off" : "Turn revaluation on"}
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
          {answers !== null && answers.multi_currency && answers.revaluation ? (
            <form className="pane-body" onSubmit={(event) => void revalue(event)} aria-labelledby="fx-revalue-title">
              <h2 id="fx-revalue-title">Revalue open items</h2>
              <div className="fields">
                <label>
                  Period end
                  <input
                    id="fx-revalue-date"
                    type="date"
                    value={revalueDate}
                    onChange={(event) => setRevalueDate(event.target.value)}
                    required
                  />
                </label>
                <label>
                  Exchange difference account
                  <select
                    id="fx-revalue-account"
                    value={differenceId}
                    onChange={(event) => setDifferenceId(event.target.value)}
                    required
                  >
                    <option value="">Choose an account</option>
                    {accounts
                      .filter((account) => account.active)
                      .map((account) => (
                        <option key={account.account_id} value={account.account_id}>
                          {account.code} {account.name}
                        </option>
                      ))}
                  </select>
                </label>
              </div>
              <div className="actions">
                <button type="submit" className="primary" disabled={busy}>
                  Post revaluation
                </button>
              </div>
            </form>
          ) : null}
        </aside>
      </div>
    </main>
  );
}
