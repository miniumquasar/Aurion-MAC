import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { FigureTable } from "./CapitalReturnsScreen";
import { send } from "./channel";
import { AccountSelect } from "./FixedAssetsScreen";
import type { AccountRecord } from "./generated/AccountRecord";
import type { FiscalYearRecord } from "./generated/FiscalYearRecord";
import type { TaxAdjustment } from "./generated/TaxAdjustment";
import type { TaxComputationView } from "./generated/TaxComputationView";
import type { TaxDirection } from "./generated/TaxDirection";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const DIRECTIONS: Record<TaxDirection, string> = { add_back: "Add back", deduct: "Deduct" };

// An adjustment as the person types it; the key keeps its fieldset across renders.
type AdjustmentForm = TaxAdjustment & { key: string };

// The working paper as the person types it: every figure is text the kernel reads.
type Form = { taxRate: string; expenseAccountId: string; liabilityAccountId: string; adjustments: AdjustmentForm[] };

const EMPTY: Form = { taxRate: "", expenseAccountId: "", liabilityAccountId: "", adjustments: [] };

function blankAdjustment(): AdjustmentForm {
  return { key: crypto.randomUUID(), description: "", direction: "add_back", amount: "", reason: "" };
}

function formOf(view: TaxComputationView): Form {
  return {
    taxRate: view.tax_rate,
    expenseAccountId: view.tax_expense_account_id,
    liabilityAccountId: view.tax_liability_account_id,
    adjustments: view.adjustments.map((adjustment) => ({ ...adjustment, key: crypto.randomUUID() })),
  };
}

const blank = (text: string) => text.trim() === "";

// The Corporate tax computation screen: a working paper for a fiscal year.
// The rate and the adjustments are the preparer's; the result, the tax and
// what is already provided are the kernel's text, worked out against the
// books. A save adds a version. Preparing only makes an ordinary journal
// draft for the Journal entry screen; nothing here posts or files.
export function CorporateTaxScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [years, setYears] = useState<FiscalYearRecord[] | undefined>(undefined);
  const [yearId, setYearId] = useState("");
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  // Undefined until the kernel has answered for the year, and when it has none.
  const [view, setView] = useState<TaxComputationView | undefined>(undefined);
  const [missing, setMissing] = useState(false);
  // Undefined until the year is read; then the saved version, or blank, as the person edits it.
  const [form, setForm] = useState<Form | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // The id of the element that takes focus after the next render.
  const focusTarget = useRef<string | undefined>(undefined);

  const load = useCallback(async (fiscalYearId: string) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "tax_computation", args: { fiscal_year_id: fiscalYearId } }, "tax_computation");
    if (turn !== asked.current) {
      return;
    }
    setView(reply.ok ? reply.value : undefined);
    setMissing(!reply.ok && reply.code === "NotFound");
    if (!reply.ok && reply.code !== "NotFound") {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
    // Figures already typed survive a reload; a year read afresh shows its saved version.
    setForm((current) => current ?? (reply.ok ? formOf(reply.value) : EMPTY));
  }, []);

  useEffect(() => {
    if (!active) {
      return;
    }
    void (async () => {
      const [list, chart] = await Promise.all([
        send({ command: "list_fiscal_years", args: {} }, "fiscal_year_list"),
        send({ command: "list_accounts", args: {} }, "account_list"),
      ]);
      if (chart.ok) {
        setAccounts(chart.value);
      } else {
        setNotice({ kind: "refused", code: chart.code, detail: chart.detail });
      }
      if (!list.ok) {
        setNotice({ kind: "refused", code: list.code, detail: list.detail });
        return;
      }
      setYears(list.value.years);
      // The years come oldest first; the latest is the one chosen first.
      setYearId((current) => (current === "" ? (list.value.years.at(-1)?.fiscal_year_id ?? "") : current));
    })();
  }, [active]);

  useEffect(() => {
    if (active && yearId !== "") {
      void load(yearId);
    }
  }, [active, yearId, load]);

  useEffect(() => {
    if (focusTarget.current !== undefined) {
      document.getElementById(focusTarget.current)?.focus();
      focusTarget.current = undefined;
    }
  });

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

  const edit = (changes: Partial<Form>) => setForm((current) => (current === undefined ? current : { ...current, ...changes }));

  const editAdjustment = (key: string, changes: Partial<TaxAdjustment>) =>
    setForm((current) =>
      current === undefined
        ? current
        : {
            ...current,
            adjustments: current.adjustments.map((adjustment) => (adjustment.key === key ? { ...adjustment, ...changes } : adjustment)),
          },
    );

  const addAdjustment = () => {
    const added = blankAdjustment();
    focusTarget.current = `${added.key}-description`;
    setForm((current) => (current === undefined ? current : { ...current, adjustments: [...current.adjustments, added] }));
  };

  const removeAdjustment = (key: string) => {
    focusTarget.current = "tax-add-adjustment";
    setForm((current) =>
      current === undefined ? current : { ...current, adjustments: current.adjustments.filter((adjustment) => adjustment.key !== key) },
    );
  };

  const incomplete =
    form === undefined ||
    [form.taxRate, form.expenseAccountId, form.liabilityAccountId].some(blank) ||
    form.adjustments.some((adjustment) => [adjustment.description, adjustment.amount, adjustment.reason].some(blank));

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (form === undefined || incomplete) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_tax_computation",
          args: {
            fiscal_year_id: yearId,
            tax_rate: form.taxRate,
            tax_expense_account_id: form.expenseAccountId,
            tax_liability_account_id: form.liabilityAccountId,
            adjustments: form.adjustments.map(({ description, direction, amount, reason }) => ({ description, direction, amount, reason })),
          },
        },
        "tax_computation",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A read still in flight is older than this answer.
      asked.current += 1;
      // A save equal to the current version writes nothing: the kernel answers with that version.
      const { version } = reply.value;
      setNotice({
        kind: "done",
        text:
          version === view?.version
            ? `Nothing changed; the computation stays at version ${version}.`
            : `Saved the computation, version ${version}. Nothing is posted.`,
      });
      setView(reply.value);
      setMissing(false);
      setForm(formOf(reply.value));
    });
  };

  const prepare = (dryRun: boolean) =>
    guarded(async () => {
      const reply = await send({ command: "prepare_tax_journal", args: { fiscal_year_id: yearId, dry_run: dryRun } }, "tax_journal_run");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      const run = reply.value;
      setNotice({
        kind: "done",
        text: !run.due
          ? run.draft_id === null
            ? "Nothing to draft."
            : `Draft ${run.draft_id} is already prepared for this year.`
          : run.dry_run
            ? `Would prepare a draft of ${run.amount} dated ${run.date}.`
            : `Prepared draft ${run.draft_id ?? ""}. Nothing is posted.`,
      });
      if (!run.dry_run) {
        await load(yearId);
      }
    });

  const nothingToShow =
    years !== undefined && years.length === 0
      ? "No fiscal year yet. Add one on the Periods and lock screen."
      : missing
        ? "No computation for this year yet."
        : undefined;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Corporate tax computation
        </h1>
        {years === undefined || years.length === 0 ? null : (
          <label className="page-head-field">
            Fiscal year
            <select
              value={yearId}
              disabled={busy}
              onChange={(event) => {
                setYearId(event.target.value);
                // The computation shown and the figures typed belong to the year they were for.
                setView(undefined);
                setForm(undefined);
                setMissing(false);
              }}
            >
              {years.map((year) => (
                <option key={year.fiscal_year_id} value={year.fiscal_year_id}>
                  {year.start} to {year.end}
                </option>
              ))}
            </select>
          </label>
        )}
        <button type="button" onClick={() => void prepare(true)} disabled={busy || view === undefined}>
          Dry run
        </button>
        <button type="button" className="primary" onClick={() => void prepare(false)} disabled={busy || view === undefined}>
          Prepare the tax journal draft
        </button>
      </header>
      <p className="summary">
        A working paper for a person to file. The rate and adjustments are the preparer&apos;s, not AURION&apos;s; AURION files
        nothing and posts nothing.
      </p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label={`The tax computation from ${view.start} to ${view.end}`}>
          <div className="stat">
            <dt>Profit before tax</dt>
            <dd>{view.profit_before_tax.value}</dd>
          </div>
          <div className="stat">
            <dt>Adjustments</dt>
            <dd>{view.adjustments_total.value}</dd>
          </div>
          <div className="stat">
            <dt>Taxable profit</dt>
            <dd>{view.taxable_profit.value}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Tax</dt>
            <dd>{view.tax.value}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="tax-computation-title">
          <div className="pane-body">
            <h2 id="tax-computation-title">
              Computation<span className="visually-hidden">, version</span> <span className="count">{view?.version ?? 0}</span>
            </h2>
            {nothingToShow === undefined ? null : <p className="pane-empty">{nothingToShow}</p>}
          </div>
          {view === undefined ? null : (
            <>
              <FigureTable
                labelledBy="tax-computation-title"
                rows={[
                  ["Result", view.result],
                  ["Tax expense added back", view.tax_expense],
                  ["Profit before tax", view.profit_before_tax],
                  ["Adjustments", view.adjustments_total],
                  ["Taxable profit", view.taxable_profit],
                  ["Loss available to carry", view.loss_to_carry],
                  ["Tax", view.tax],
                ]}
              />
              <div className="pane-body">
                <h2 id="tax-journal-title">Tax journal</h2>
                <p>
                  {view.draft_id === null ? (
                    <span className="status status-pending">No draft for this version</span>
                  ) : (
                    <span className="status status-pass">Draft {view.draft_id} prepared</span>
                  )}
                </p>
              </div>
              <FigureTable
                labelledBy="tax-journal-title"
                rows={[
                  ["Already provided", view.provided],
                  ["Draft amount", view.difference],
                ]}
              />
              <div className="pane-body">
                <h2 id="tax-adjustments-title">
                  Adjustments <span className="count">{view.adjustments.length}</span>
                </h2>
              </div>
              {view.adjustments.length === 0 ? null : (
                <table aria-labelledby="tax-adjustments-title">
                  <thead>
                    <tr>
                      <th scope="col">Description</th>
                      <th scope="col">Direction</th>
                      <th scope="col" className="amount">
                        Amount
                      </th>
                      <th scope="col">Reason</th>
                    </tr>
                  </thead>
                  <tbody>
                    {view.adjustments.map((adjustment, index) => (
                      <tr key={`${index}:${adjustment.description}`}>
                        <th scope="row">{adjustment.description}</th>
                        <td>{DIRECTIONS[adjustment.direction]}</td>
                        <td className="amount">{adjustment.amount}</td>
                        <td>{adjustment.reason}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The computation in the form">
          {form === undefined ? (
            <p className="pane-empty">Choose a fiscal year.</p>
          ) : (
            <form className="pane-body" onSubmit={save} aria-labelledby="tax-form-title">
              <h2 id="tax-form-title">Rate, accounts and adjustments</h2>
              <div className="fields">
                <label>
                  Tax rate %
                  <input
                    className="amount"
                    value={form.taxRate}
                    onChange={(event) => edit({ taxRate: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    required
                  />
                </label>
                <AccountSelect
                  label="Tax expense account"
                  type="expense"
                  accounts={accounts}
                  value={form.expenseAccountId}
                  onChange={(expenseAccountId) => edit({ expenseAccountId })}
                />
                <AccountSelect
                  label="Tax liability account"
                  type="liability"
                  accounts={accounts}
                  value={form.liabilityAccountId}
                  onChange={(liabilityAccountId) => edit({ liabilityAccountId })}
                />
              </div>
              {form.adjustments.map((adjustment, index) => (
                <fieldset key={adjustment.key} className="fields">
                  <legend>Adjustment {index + 1}</legend>
                  <label className="wide">
                    Description
                    <input
                      id={`${adjustment.key}-description`}
                      value={adjustment.description}
                      onChange={(event) => editAdjustment(adjustment.key, { description: event.target.value })}
                      autoComplete="off"
                      required
                    />
                  </label>
                  <label>
                    Direction
                    <select
                      value={adjustment.direction}
                      onChange={(event) =>
                        editAdjustment(adjustment.key, { direction: event.target.value === "deduct" ? "deduct" : "add_back" })
                      }
                    >
                      <option value="add_back">{DIRECTIONS.add_back}</option>
                      <option value="deduct">{DIRECTIONS.deduct}</option>
                    </select>
                  </label>
                  <label>
                    Amount
                    <input
                      className="amount"
                      value={adjustment.amount}
                      onChange={(event) => editAdjustment(adjustment.key, { amount: event.target.value })}
                      autoComplete="off"
                      inputMode="decimal"
                      required
                    />
                  </label>
                  <label className="wide">
                    Reason
                    <input
                      value={adjustment.reason}
                      onChange={(event) => editAdjustment(adjustment.key, { reason: event.target.value })}
                      autoComplete="off"
                      required
                    />
                  </label>
                  <button type="button" onClick={() => removeAdjustment(adjustment.key)}>
                    Remove adjustment {index + 1}
                  </button>
                </fieldset>
              ))}
              <div className="actions">
                <button id="tax-add-adjustment" type="button" onClick={addAdjustment}>
                  Add adjustment
                </button>
                <button type="submit" className="primary" disabled={busy || incomplete || yearId === ""}>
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
