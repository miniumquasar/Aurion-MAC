import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { CreditProvisionRunView } from "./generated/CreditProvisionRunView";
import type { ExpectedCreditLossView } from "./generated/ExpectedCreditLossView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// One of the two account choices in the page head.
export function AccountSelect({
  label,
  accounts,
  value,
  disabled,
  onChange,
}: {
  label: string;
  accounts: AccountRecord[];
  value: string;
  disabled: boolean;
  onChange: (accountId: string) => void;
}) {
  return (
    <label className="page-head-field">
      {label}
      <select value={value} disabled={disabled} onChange={(event) => onChange(event.target.value)}>
        <option value="">Choose an account</option>
        {accounts.map((account) => (
          <option key={account.account_id} value={account.account_id}>
            {account.code} {account.name}
          </option>
        ))}
      </select>
    </label>
  );
}

function runWords(run: CreditProvisionRunView): string {
  if (run.already_prepared) {
    return "Already prepared for this date.";
  }
  if (run.dry_run) {
    return "Dry run: nothing was written.";
  }
  return run.draft_id === null ? "No difference." : "Draft prepared.";
}

// The Expected credit loss screen: the open receivables as at a date, each
// aged bucket at its loss rate. A save adds a version of the rates. Preparing
// only makes one ordinary journal draft for the Journal entry screen; nothing
// here posts. Every amount, loss and difference is the kernel's text; the
// screen computes none of them.
export function CreditRiskScreen({ active, titleId }: ScreenProps) {
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [asAt, setAsAt] = useState(today);
  const [provisionId, setProvisionId] = useState("");
  const [expenseId, setExpenseId] = useState("");
  // Undefined until the kernel has answered.
  const [report, setReport] = useState<ExpectedCreditLossView | undefined>(undefined);
  // The rates as the person types them; undefined while they are the kernel's.
  const [rates, setRates] = useState<string[] | undefined>(undefined);
  const [run, setRun] = useState<CreditProvisionRunView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the report requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const load = useCallback(async (date: string, provisionAccountId: string) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send(
      { command: "expected_credit_loss", args: { as_at: date, provision_account_id: provisionAccountId === "" ? null : provisionAccountId } },
      "expected_credit_loss",
    );
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setReport(undefined);
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setReport(reply.value);
  }, []);

  useEffect(() => {
    if (!active) {
      return;
    }
    void (async () => {
      const reply = await send({ command: "list_accounts", args: {} }, "account_list");
      if (reply.ok) {
        setAccounts(reply.value);
      }
    })();
  }, [active]);

  // Read on activation and on a change of date or provision account; a date
  // still being typed is not asked for.
  const whole = asAt.trim().length === "YYYY-MM-DD".length;
  useEffect(() => {
    if (active && whole) {
      void load(asAt.trim(), provisionId);
    }
  }, [active, whole, asAt, provisionId, load]);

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

  const buckets = report?.buckets ?? [];
  const customers = report?.customers ?? [];
  const typed = rates ?? buckets.map((bucket) => bucket.rate);

  const editRate = (at: number, value: string) => setRates(typed.map((rate, index) => (index === at ? value : rate)));

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (report === undefined) {
      return;
    }
    void guarded(async () => {
      const reply = await send({ command: "save_loss_rates", args: { rates: typed } }, "loss_rates_saved");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the current version writes nothing: the kernel answers with that version.
      const { version } = reply.value;
      setNotice({
        kind: "done",
        text:
          version !== report.version
            ? `Saved the loss rates, version ${version}. Nothing is posted.`
            : version === 0
              ? "Nothing to save: every rate is zero."
              : `Nothing changed; the loss rates stay at version ${version}.`,
      });
      // What an earlier run found belongs to the earlier rates.
      setRun(undefined);
      setRates(undefined);
      await load(report.as_at, provisionId);
    });
  };

  const prepare = (dryRun: boolean) =>
    guarded(async () => {
      const reply = await send(
        {
          command: "prepare_credit_provision",
          args: { as_at: asAt.trim(), provision_account_id: provisionId, expense_account_id: expenseId, dry_run: dryRun },
        },
        "credit_provision_run",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setRun(reply.value);
      setNotice({
        kind: "done",
        text: `As at ${reply.value.as_at}: expected loss ${reply.value.expected_loss}, allowance in the ledger ${reply.value.ledger_allowance}, difference ${reply.value.difference}. Nothing is posted.`,
      });
      await load(reply.value.as_at, provisionId);
    });

  const inUse = accounts.filter((account) => account.active);
  // The kernel takes an asset or liability account with no flag for the allowance.
  const provisionAccounts = inUse.filter(
    (account) => (account.type === "asset" || account.type === "liability") && account.flags.length === 0,
  );
  const expenseAccounts = inUse.filter((account) => account.type === "expense");
  // Unsaved rates are not the kernel's: a run would use the saved version.
  const notReady = busy || !whole || provisionId === "" || expenseId === "" || rates !== undefined;
  const noAccount = <dd className="stat-words">Choose a provision account</dd>;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Expected credit loss
        </h1>
        <label className="page-head-field">
          As at
          <input
            value={asAt}
            disabled={busy}
            onChange={(event) => {
              setAsAt(event.target.value);
              // What a run found, or a refusal, belongs to the date it was as at.
              setRun(undefined);
              setNotice(NO_NOTICE);
            }}
            placeholder="YYYY-MM-DD"
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
        <AccountSelect
          label="Provision account"
          accounts={provisionAccounts}
          value={provisionId}
          disabled={busy}
          onChange={(accountId) => {
            setProvisionId(accountId);
            setRun(undefined);
            setNotice(NO_NOTICE);
          }}
        />
        <AccountSelect
          label="Expense account"
          accounts={expenseAccounts}
          value={expenseId}
          disabled={busy}
          onChange={(accountId) => {
            setExpenseId(accountId);
            setRun(undefined);
          }}
        />
        <button type="button" onClick={() => void prepare(true)} disabled={notReady}>
          Dry run
        </button>
        <button type="button" className="primary" onClick={() => void prepare(false)} disabled={notReady}>
          Prepare the provision draft
        </button>
      </header>
      <p className="summary">
        Loss rates are your estimate. The draft appears under Drafts on the Journal entry screen, where a person posts it.
        Post it before preparing a later date; a date before one already prepared is refused. Save changed rates before
        a run.
      </p>
      <Notices notice={notice} />
      {run === undefined ? null : <p className="summary">{runWords(run)}</p>}

      {report === undefined ? null : (
        <dl className="stats" aria-label={`The expected credit loss as at ${report.as_at}`}>
          <div className="stat">
            <dt>Gross receivables</dt>
            <dd>{report.gross}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Expected loss</dt>
            <dd>{report.expected_loss}</dd>
          </div>
          <div className="stat">
            <dt>Allowance in the ledger</dt>
            {report.ledger_allowance === null ? noAccount : <dd>{report.ledger_allowance}</dd>}
          </div>
          <div className="stat">
            <dt>Difference</dt>
            {report.difference === null ? noAccount : <dd>{report.difference}</dd>}
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="loss-rates-title">
          <form className="pane-body" onSubmit={save}>
            <h2 id="loss-rates-title">
              Loss rates<span className="visually-hidden">, version</span> <span className="count">{report?.version ?? 0}</span>
            </h2>
            {report === undefined ? null : (
              <table aria-labelledby="loss-rates-title">
                <thead>
                  <tr>
                    <th scope="col">Bucket</th>
                    <th scope="col" className="amount">
                      Gross
                    </th>
                    <th scope="col" className="amount">
                      Rate %
                    </th>
                    <th scope="col" className="amount">
                      Expected loss
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {buckets.map((bucket, index) => (
                    <tr key={bucket.label}>
                      <th scope="row">{bucket.label}</th>
                      <td className="amount">{bucket.gross}</td>
                      <td className="amount">
                        <input
                          className="amount"
                          value={typed[index] ?? ""}
                          onChange={(event) => editRate(index, event.target.value)}
                          inputMode="decimal"
                          autoComplete="off"
                          aria-label={`Rate % for ${bucket.label}`}
                        />
                      </td>
                      <td className="amount">{bucket.expected_loss}</td>
                    </tr>
                  ))}
                  <tr className="total-line">
                    <th scope="row">Total</th>
                    <td className="amount">{report.gross}</td>
                    <td />
                    <td className="amount">{report.expected_loss}</td>
                  </tr>
                </tbody>
              </table>
            )}
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || report === undefined}>
                Save as a new version
              </button>
            </div>
          </form>
        </section>

        <aside className="pane pane-detail" aria-labelledby="loss-customers-title">
          <div className="pane-body">
            <h2 id="loss-customers-title">
              Customers <span className="count">{customers.length}</span>
            </h2>
            {report === undefined ? null : customers.length === 0 ? (
              <p className="pane-empty">No open receivables as at this date.</p>
            ) : (
              <table aria-labelledby="loss-customers-title">
                <thead>
                  <tr>
                    <th scope="col">Customer</th>
                    <th scope="col" className="amount">
                      Gross
                    </th>
                    <th scope="col" className="amount">
                      Expected loss
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {customers.map((customer) => (
                    <tr key={customer.contact_id}>
                      <th scope="row">{customer.name}</th>
                      <td className="amount">{customer.gross}</td>
                      <td className="amount">{customer.expected_loss}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>
        </aside>
      </div>
    </main>
  );
}
