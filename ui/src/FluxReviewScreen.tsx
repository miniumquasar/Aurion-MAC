import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { FluxPeriod } from "./generated/FluxPeriod";
import type { FluxReviewView } from "./generated/FluxReviewView";
import type { FluxRow } from "./generated/FluxRow";
import type { FluxStatus } from "./generated/FluxStatus";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const STATUSES: Record<FluxStatus, { label: string; className: string }> = {
  unexplained: { label: "Unexplained", className: "status status-fail" },
  explained: { label: "Explained", className: "status status-pass" },
  within: { label: "Within", className: "status status-pending" },
};

type Thresholds = { amount: string; percent: string };

// The explanation of one account as the person types it, and the two periods it is written for.
type Form = { accountId: string; periods: string; text: string };

const keyOf = (period: FluxPeriod) => `${period.from}/${period.to}`;
const pairOf = (view: FluxReviewView) => `${keyOf(view.current)}|${keyOf(view.prior)}`;

// The Flux review screen: each account's movement between two periods, marked
// when it is over the thresholds, with the explanation a person saved for it.
// A save adds a version of the explanation; nothing here posts. Every amount,
// movement, percentage, status and count is the kernel's; the screen computes none.
export function FluxReviewScreen({ active, titleId }: ScreenProps) {
  const [view, setView] = useState<FluxReviewView | undefined>(undefined);
  const [typed, setTyped] = useState<Thresholds>({ amount: "", percent: "" });
  // The thresholds of the review on screen: a change of period or a save keeps them, not what was typed since.
  const shown = useRef<Thresholds>({ amount: "", percent: "" });
  const [form, setForm] = useState<Form | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  // The kernel answers NotFound to a request without periods only when the book has no fiscal year.
  const [noYear, setNoYear] = useState(false);
  const inFlight = useRef(false);
  // Counts the review requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // The id of the element that takes focus after the next render.
  const focusTarget = useRef<string | undefined>(undefined);

  const load = useCallback(async (current: FluxPeriod | null, prior: FluxPeriod | null, thresholds: Thresholds) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send(
      { command: "flux_review", args: { current, prior, threshold_amount: thresholds.amount, threshold_percent: thresholds.percent } },
      "flux_review",
    );
    if (turn !== asked.current) {
      return undefined;
    }
    if (!reply.ok && reply.code === "NotFound" && current === null && prior === null) {
      setNoYear(true);
      setNotice(NO_NOTICE);
      return undefined;
    }
    if (!reply.ok) {
      // The review on screen stays: a refused threshold or period changed nothing.
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return undefined;
    }
    shown.current = thresholds;
    setNoYear(false);
    setView(reply.value);
    return reply.value;
  }, []);

  // On activation the kernel picks the periods: today's month against the one before.
  useEffect(() => {
    if (active) {
      void load(null, null, shown.current);
    }
  }, [active, load]);

  useEffect(() => {
    if (focusTarget.current !== undefined) {
      document.getElementById(focusTarget.current)?.focus();
      focusTarget.current = undefined;
    }
  });

  const rows = view?.rows ?? [];
  // A form written for other periods than the ones on screen is not shown and cannot be saved.
  const chosen =
    form === undefined || view === undefined || form.periods !== pairOf(view)
      ? undefined
      : rows.find((row) => row.account_id === form.accountId);

  const choose = (row: FluxRow) => {
    if (view === undefined) {
      return;
    }
    focusTarget.current = "flux-explanation";
    setForm({ accountId: row.account_id, periods: pairOf(view), text: row.explanation?.explanation ?? "" });
    setNotice({ kind: "done", text: `Loaded ${row.code} ${row.name} into the form.` });
  };

  // An explanation belongs to the two periods it was written for, so a change of either closes the form.
  const changePeriod = (which: "current" | "prior", key: string) => {
    const period = view?.periods.find((candidate) => keyOf(candidate) === key);
    if (view === undefined || period === undefined) {
      return;
    }
    setForm(undefined);
    setNotice(NO_NOTICE);
    void load(which === "current" ? period : view.current, which === "prior" ? period : view.prior, shown.current);
  };

  const show = async () => {
    const next = await load(view?.current ?? null, view?.prior ?? null, typed);
    if (next !== undefined) {
      setNotice(NO_NOTICE);
    }
  };

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (view === undefined || form === undefined || chosen === undefined || inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    void (async () => {
      try {
        const reply = await send(
          {
            command: "save_flux_explanation",
            args: { account_id: form.accountId, current: view.current, prior: view.prior, explanation: form.text },
          },
          "flux_explanation_saved",
        );
        if (!reply.ok) {
          setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
          return;
        }
        // A save equal to the current version writes nothing: the kernel answers with that version.
        const { version } = reply.value;
        setNotice({
          kind: "done",
          text:
            version === chosen.explanation?.version
              ? `Nothing changed; the explanation stays at version ${version}.`
              : `Saved the explanation of ${chosen.code} ${chosen.name}, version ${version}. Nothing is posted.`,
        });
        const next = await load(view.current, view.prior, shown.current);
        const row = next?.rows.find((candidate) => candidate.account_id === form.accountId);
        if (next !== undefined && row !== undefined) {
          // The form shows the text as the kernel now holds it.
          setForm({ accountId: row.account_id, periods: pairOf(next), text: row.explanation?.explanation ?? "" });
        }
      } finally {
        inFlight.current = false;
        setBusy(false);
      }
    })();
  };

  const periodSelect = (label: string, which: "current" | "prior", value: FluxPeriod, periods: FluxPeriod[]) => (
    <label className="page-head-field">
      {label}
      <select value={keyOf(value)} disabled={busy} onChange={(event) => changePeriod(which, event.target.value)}>
        {periods.map((period) => (
          <option key={keyOf(period)} value={keyOf(period)}>
            {period.from} to {period.to}
          </option>
        ))}
      </select>
    </label>
  );

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Flux review
        </h1>
        {view === undefined ? null : periodSelect("Period", "current", view.current, view.periods)}
        {view === undefined ? null : periodSelect("Compared with", "prior", view.prior, view.periods)}
        <label className="page-head-field">
          Amount over
          <input
            className="amount"
            value={typed.amount}
            onChange={(event) => setTyped((current) => ({ ...current, amount: event.target.value }))}
            inputMode="decimal"
            autoComplete="off"
          />
        </label>
        <label className="page-head-field">
          Percent over
          <input
            className="amount"
            value={typed.percent}
            onChange={(event) => setTyped((current) => ({ ...current, percent: event.target.value }))}
            inputMode="decimal"
            autoComplete="off"
          />
        </label>
        <button type="button" className="primary" onClick={() => void show()} disabled={busy}>
          Show
        </button>
      </header>
      <p className="summary">Nothing here is posted.</p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label={`Movements of ${view.current.from} to ${view.current.to} against ${view.prior.from} to ${view.prior.to}`}>
          <div className="stat stat-key">
            <dt>Over threshold</dt>
            <dd>{view.over_threshold}</dd>
          </div>
          <div className="stat">
            <dt>Explained</dt>
            <dd>{view.explained}</dd>
          </div>
          <div className="stat">
            <dt>Still unexplained</dt>
            <dd>{view.unexplained}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="flux-movements-title">
          <div className="pane-body">
            <h2 id="flux-movements-title">
              Movements <span className="count">{rows.length}</span>
            </h2>
            {noYear ? <p className="pane-empty">No fiscal year yet. Add one on the Periods and lock screen.</p> : null}
            {view !== undefined && rows.length === 0 ? <p className="pane-empty">No account has an amount in either period.</p> : null}
          </div>
          {rows.length === 0 ? null : (
            <table aria-labelledby="flux-movements-title">
              <thead>
                <tr>
                  <th scope="col">Code</th>
                  <th scope="col">Account</th>
                  <th scope="col">Section</th>
                  <th scope="col" className="amount">
                    Current
                  </th>
                  <th scope="col" className="amount">
                    Prior
                  </th>
                  <th scope="col" className="amount">
                    Movement
                  </th>
                  <th scope="col" className="amount">
                    %
                  </th>
                  <th scope="col">Status</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((row) => (
                  <tr
                    key={row.account_id}
                    tabIndex={0}
                    className={row.account_id === chosen?.account_id ? "row-action row-current" : "row-action"}
                    aria-label={`${row.code} ${row.name}: movement ${row.movement}, ${STATUSES[row.status].label}. Press Enter to explain it.`}
                    onClick={() => choose(row)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        choose(row);
                      }
                    }}
                  >
                    <td className="name">{row.code}</td>
                    <th scope="row">{row.name}</th>
                    <td>{row.section}</td>
                    <td className="amount">{row.current}</td>
                    <td className="amount">{row.prior}</td>
                    <td className="amount">{row.movement}</td>
                    <td className="amount">{row.movement_percent ?? "n/a"}</td>
                    <td>
                      <span className={STATUSES[row.status].className}>{STATUSES[row.status].label}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The explanation of the chosen account">
          {form === undefined || chosen === undefined ? (
            <p className="pane-empty">Choose an account.</p>
          ) : (
            <form className="pane-body" onSubmit={save} aria-labelledby="flux-form-title">
              <h2 id="flux-form-title">
                {chosen.code} {chosen.name}
                <span className="visually-hidden">, explanation version</span>{" "}
                <span className="count">{chosen.explanation?.version ?? 0}</span>
              </h2>
              <div className="fields">
                <label className="wide">
                  Explanation
                  <textarea
                    id="flux-explanation"
                    value={form.text}
                    onChange={(event) => setForm({ ...form, text: event.target.value })}
                    rows={6}
                    aria-describedby={chosen.explanation === null ? undefined : "flux-explanation-hint"}
                  />
                </label>
                {chosen.explanation === null ? null : (
                  <p id="flux-explanation-hint" className="hint">
                    Saved {chosen.explanation.saved_at}
                  </p>
                )}
              </div>
              <div className="actions">
                <button type="submit" className="primary" disabled={busy}>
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
