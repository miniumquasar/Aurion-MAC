import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { CapitalResult } from "./generated/CapitalResult";
import type { CapitalStructureRecord } from "./generated/CapitalStructureRecord";
import type { CapitalStructureView } from "./generated/CapitalStructureView";
import type { ReturnsView } from "./generated/ReturnsView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The assumptions as the person types them: every rate is text the kernel reads.
type Assumptions = { costOfEquity: string; costOfDebt: string; taxRate: string; debtAccounts: string[] };

const EMPTY: Assumptions = { costOfEquity: "", costOfDebt: "", taxRate: "", debtAccounts: [] };

function assumptionsOf(record: CapitalStructureRecord): Assumptions {
  return {
    costOfEquity: record.cost_of_equity,
    costOfDebt: record.cost_of_debt,
    taxRate: record.tax_rate,
    debtAccounts: record.debt_accounts,
  };
}

// Figure, value and basis, one row each; the last row is the total line.
export function FigureTable({ labelledBy, rows }: { labelledBy: string; rows: [string, CapitalResult][] }) {
  return (
    <table aria-labelledby={labelledBy}>
      <thead>
        <tr>
          <th scope="col">Figure</th>
          <th scope="col" className="amount">
            Value
          </th>
          <th scope="col">Basis</th>
        </tr>
      </thead>
      <tbody>
        {rows.map(([label, figure], index) => (
          <tr key={label} className={index === rows.length - 1 ? "total-line" : undefined}>
            <th scope="row">{label}</th>
            <td className="amount">{figure.value}</td>
            <td>{figure.basis}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

// The Cost of capital screen: the assumptions a person types, weighed with
// the book values as at a date. A save adds a version. Nothing here posts or
// drafts. Every figure, weight and rate is the kernel's text; the screen
// computes none of them.
export function CapitalStructureScreen({ active, titleId }: ScreenProps) {
  // Undefined until the chart has loaded.
  const [accounts, setAccounts] = useState<AccountRecord[] | undefined>(undefined);
  const [asAt, setAsAt] = useState(today);
  // Undefined until the kernel has answered for the date.
  const [view, setView] = useState<CapitalStructureView | undefined>(undefined);
  // The saved version; a refused date keeps it, nothing saved clears it.
  const [record, setRecord] = useState<CapitalStructureRecord | undefined>(undefined);
  const [missing, setMissing] = useState(false);
  // The assumptions as typed; undefined while they are the saved version's.
  const [typed, setTyped] = useState<Assumptions | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const load = useCallback(async (date: string) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "capital_structure", args: { as_at: date } }, "capital_structure");
    if (turn !== asked.current) {
      return;
    }
    setView(reply.ok ? reply.value : undefined);
    if (reply.ok) {
      setRecord(reply.value.assumptions);
      setMissing(false);
    } else if (reply.code === "NotFound") {
      setRecord(undefined);
      setMissing(true);
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
  }, []);

  useEffect(() => {
    if (!active) {
      return;
    }
    void (async () => {
      const reply = await send({ command: "list_accounts", args: {} }, "account_list");
      if (reply.ok) {
        setAccounts(reply.value);
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    })();
  }, [active]);

  // Read on activation and on each whole date; a date still being typed is not asked for.
  const whole = asAt.trim().length === "YYYY-MM-DD".length;
  useEffect(() => {
    if (active && whole) {
      void load(asAt.trim());
    }
  }, [active, whole, asAt, load]);

  const form = typed ?? (record === undefined ? EMPTY : assumptionsOf(record));
  const edit = (changes: Partial<Assumptions>) => setTyped({ ...form, ...changes });
  const toggle = (accountId: string, on: boolean) =>
    edit({ debtAccounts: on ? [...form.debtAccounts, accountId] : form.debtAccounts.filter((id) => id !== accountId) });

  const incomplete = [form.costOfEquity, form.costOfDebt, form.taxRate].some((text) => text.trim() === "");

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
          command: "save_capital_structure",
          args: {
            cost_of_equity: form.costOfEquity,
            cost_of_debt: form.costOfDebt,
            tax_rate: form.taxRate,
            debt_accounts: form.debtAccounts,
          },
        },
        "capital_structure_saved",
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
          version === record?.version
            ? `Nothing changed; the assumptions stay at version ${version}.`
            : `Saved the assumptions, version ${version}. Nothing is posted.`,
      });
      setRecord(reply.value);
      setTyped(undefined);
      setMissing(false);
      if (whole) {
        await load(asAt.trim());
      }
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  // A chosen account retyped since the save is shown too, so it can be cleared.
  const liabilities = (accounts ?? []).filter(
    (account) => account.type === "liability" || form.debtAccounts.includes(account.account_id),
  );

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Cost of capital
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
      <p className="summary">Assumptions typed by a person, at book values. Nothing is posted.</p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label={`The cost of capital as at ${view.as_at}`}>
          <div className="stat">
            <dt>Debt</dt>
            <dd>{view.debt.value}</dd>
          </div>
          <div className="stat">
            <dt>Equity</dt>
            <dd>{view.equity.value}</dd>
          </div>
          <div className="stat">
            <dt>Debt weight</dt>
            <dd>{view.debt_weight.value}</dd>
          </div>
          <div className="stat">
            <dt>After-tax cost of debt</dt>
            <dd>{view.after_tax_cost_of_debt.value}</dd>
          </div>
          <div className="stat stat-key">
            <dt>WACC</dt>
            <dd>{view.wacc.value}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="capital-structure-title">
          <div className="pane-body">
            <h2 id="capital-structure-title">Cost of capital{view === undefined ? null : ` as at ${view.as_at}`}</h2>
            {missing ? <p className="pane-empty">No assumptions are saved yet.</p> : null}
          </div>
          {view === undefined ? null : (
            <FigureTable
              labelledBy="capital-structure-title"
              rows={[
                ["Debt", view.debt],
                ["Equity", view.equity],
                ["Capital", view.capital],
                ["Debt weight", view.debt_weight],
                ["Equity weight", view.equity_weight],
                ["After-tax cost of debt", view.after_tax_cost_of_debt],
                ["WACC", view.wacc],
              ]}
            />
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The assumptions in the form">
          <form className="pane-body" onSubmit={(event) => void save(event)} aria-labelledby="capital-assumptions-title">
            <h2 id="capital-assumptions-title">
              Assumptions<span className="visually-hidden">, version</span> <span className="count">{record?.version ?? 0}</span>
            </h2>
            <div className="fields">
              <label>
                Cost of equity %
                <input
                  className="amount"
                  value={form.costOfEquity}
                  onChange={(event) => edit({ costOfEquity: event.target.value })}
                  autoComplete="off"
                  inputMode="decimal"
                  required
                />
              </label>
              <label>
                Cost of debt %
                <input
                  className="amount"
                  value={form.costOfDebt}
                  onChange={(event) => edit({ costOfDebt: event.target.value })}
                  autoComplete="off"
                  inputMode="decimal"
                  required
                />
              </label>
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
            </div>
            <fieldset className="checks">
              <legend>Interest-bearing debt</legend>
              {accounts !== undefined && liabilities.length === 0 ? <p className="hint">No liability account yet.</p> : null}
              {liabilities.map((account) => (
                <label key={account.account_id}>
                  <input
                    type="checkbox"
                    checked={form.debtAccounts.includes(account.account_id)}
                    onChange={(event) => toggle(account.account_id, event.target.checked)}
                  />
                  {account.code} {account.name}
                </label>
              ))}
            </fieldset>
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

// The Returns and EVA screen: the profit and loss result of a period, less
// tax, against the capital on its last day at the saved cost of capital.
// Read-only. Every figure is the kernel's text; the screen computes none.
export function ReturnsScreen({ active, titleId }: ScreenProps) {
  const [from, setFrom] = useState(`${today().slice(0, 4)}-01-01`);
  const [to, setTo] = useState(today);
  // Undefined until the kernel has answered for the period.
  const [view, setView] = useState<ReturnsView | undefined>(undefined);
  const [missing, setMissing] = useState(false);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const load = useCallback(async (first: string, last: string) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "returns_and_eva", args: { from: first, to: last } }, "returns");
    if (turn !== asked.current) {
      return;
    }
    setView(reply.ok ? reply.value : undefined);
    setMissing(!reply.ok && reply.code === "NotFound");
    setNotice(reply.ok || reply.code === "NotFound" ? NO_NOTICE : { kind: "refused", code: reply.code, detail: reply.detail });
  }, []);

  // Read on activation, so assumptions saved meanwhile are used; the period is the one on the form.
  useEffect(() => {
    if (active) {
      void load(from, to);
    }
    // Only activation reads by itself; a changed period waits for Show.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, load]);

  const show = (event: FormEvent) => {
    event.preventDefault();
    void load(from, to);
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Returns and EVA
        </h1>
        <form className="fields" onSubmit={show} aria-label="Period">
          <label>
            From <input placeholder="YYYY-MM-DD" autoComplete="off" value={from} onChange={(event) => setFrom(event.target.value)} required />
          </label>
          <label>
            To <input placeholder="YYYY-MM-DD" autoComplete="off" value={to} onChange={(event) => setTo(event.target.value)} required />
          </label>
          <button type="submit" className="primary">
            Show returns
          </button>
        </form>
      </header>
      <p className="summary">
        Operating result is the profit and loss Result line; capital is at book value on the last day. Nothing is posted.
      </p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label={`Returns from ${view.from} to ${view.to}`}>
          <div className="stat">
            <dt>NOPAT</dt>
            <dd>{view.nopat.value}</dd>
          </div>
          <div className="stat">
            <dt>ROIC</dt>
            <dd>{view.roic.value}</dd>
          </div>
          <div className="stat">
            <dt>WACC</dt>
            <dd>{view.structure.wacc.value}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Economic profit</dt>
            <dd>{view.economic_profit.value}</dd>
          </div>
        </dl>
      )}

      <section className="pane" aria-labelledby="returns-title">
        <div className="pane-body">
          <h2 id="returns-title">
            {view === undefined ? (
              "Returns"
            ) : (
              <>
                {view.from} to {view.to} <span className="count">{view.days} days</span>
              </>
            )}
          </h2>
          {missing ? <p className="pane-empty">Save the assumptions on Cost of capital first.</p> : null}
        </div>
        {view === undefined ? null : (
          <FigureTable
            labelledBy="returns-title"
            rows={[
              ["Operating result", view.operating_result],
              ["NOPAT", view.nopat],
              ["Invested capital", view.structure.capital],
              ["ROIC", view.roic],
              ["WACC", view.structure.wacc],
              ["Capital charge", view.capital_charge],
              ["Economic profit", view.economic_profit],
            ]}
          />
        )}
      </section>
    </main>
  );
}
