import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountFlag } from "./generated/AccountFlag";
import type { AccountRecord } from "./generated/AccountRecord";
import type { AccountType } from "./generated/AccountType";
import type { AnalysisClass } from "./generated/AnalysisClass";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const TYPES: { value: AccountType; label: string }[] = [
  { value: "asset", label: "Asset" },
  { value: "liability", label: "Liability" },
  { value: "equity", label: "Equity" },
  { value: "income", label: "Income" },
  { value: "expense", label: "Expense" },
];

type Control = "none" | "control_ar" | "control_ap" | "control_tax" | "control_bank";

const CONTROLS: { value: Control; label: string }[] = [
  { value: "none", label: "None" },
  { value: "control_ar", label: "Receivables (AR)" },
  { value: "control_ap", label: "Payables (AP)" },
  { value: "control_tax", label: "Tax" },
  { value: "control_bank", label: "Bank" },
];

const CLASSES: { value: AnalysisClass; label: string }[] = [
  { value: "cash", label: "Cash" },
  { value: "trade_receivables", label: "Trade receivables" },
  { value: "inventory", label: "Inventory" },
  { value: "other_current_assets", label: "Other current assets" },
  { value: "non_current_assets", label: "Non-current assets" },
  { value: "trade_payables", label: "Trade payables" },
  { value: "other_current_liabilities", label: "Other current liabilities" },
  { value: "non_current_liabilities", label: "Non-current liabilities" },
  { value: "equity", label: "Equity" },
  { value: "revenue", label: "Revenue" },
  { value: "cost_of_sales", label: "Cost of sales" },
  { value: "operating_expenses", label: "Operating expenses" },
  { value: "finance_costs", label: "Finance costs" },
  { value: "tax_expense", label: "Tax expense" },
  { value: "other_income", label: "Other income" },
];

const FLAG_LABEL: Record<AccountFlag, string> = {
  control_ar: "AR control",
  control_ap: "AP control",
  control_tax: "Tax control",
  control_bank: "Bank",
  suspense: "Suspense",
  retained_earnings: "Retained earnings",
  restricted_equity: "Restricted equity",
};

const TYPE_LABEL: Record<AccountType, string> = {
  asset: "Asset",
  liability: "Liability",
  equity: "Equity",
  income: "Income",
  expense: "Expense",
};

type Form = {
  accountId: string | undefined;
  code: string;
  name: string;
  altName: string;
  type: AccountType;
  control: Control;
  suspense: boolean;
  retainedEarnings: boolean;
  restrictedEquity: boolean;
  analysisClass: AnalysisClass | "";
  active: boolean;
};

const EMPTY_FORM: Form = {
  accountId: undefined,
  code: "",
  name: "",
  altName: "",
  type: "asset",
  control: "none",
  suspense: false,
  retainedEarnings: false,
  restrictedEquity: false,
  analysisClass: "",
  active: true,
};

function formOf(account: AccountRecord): Form {
  const control = CONTROLS.find(
    (entry) => entry.value !== "none" && account.flags.includes(entry.value),
  );
  return {
    accountId: account.account_id,
    code: account.code,
    name: account.name,
    altName: account.alt_name ?? "",
    type: account.type,
    control: control?.value ?? "none",
    suspense: account.flags.includes("suspense"),
    retainedEarnings: account.flags.includes("retained_earnings"),
    restrictedEquity: account.flags.includes("restricted_equity"),
    analysisClass: account.analysis_class ?? "",
    active: account.active,
  };
}

function flagsOf(form: Form): AccountFlag[] {
  const flags: AccountFlag[] = [];
  if (form.control !== "none") {
    flags.push(form.control);
  }
  if (form.suspense) {
    flags.push("suspense");
  }
  if (form.retainedEarnings) {
    flags.push("retained_earnings");
  }
  if (form.restrictedEquity) {
    flags.push("restricted_equity");
  }
  return flags;
}

// The Accounts screen: the chart, and one form that creates an account or
// saves a new version of the one loaded into it. An account is never
// deleted; saving with Active off deactivates it.
export function AccountsScreen({ active, titleId }: ScreenProps) {
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [form, setForm] = useState<Form>(EMPTY_FORM);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_accounts", args: {} }, "account_list");
    if (reply.ok) {
      setAccounts(reply.value);
      return reply.value;
    }
    setNotice({ kind: "refused", code: reply.code });
    return undefined;
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const edit = (changes: Partial<Form>) => setForm((current) => ({ ...current, ...changes }));

  const save = async () => {
    // One save at a time: a second Ctrl+S on a new account would send a
    // second create, refused as CodeTaken over the first one's success.
    // The ref, not the state, is the guard: two key presses can arrive
    // before React renders the new state.
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    const done = () => {
      inFlight.current = false;
      setBusy(false);
    };
    const reply = await send(
      {
        command: "save_account",
        args: {
          account_id: form.accountId,
          code: form.code,
          name: form.name,
          alt_name: form.altName === "" ? undefined : form.altName,
          type: form.type,
          flags: flagsOf(form),
          analysis_class: form.analysisClass === "" ? undefined : form.analysisClass,
          active: form.active,
        },
      },
      "master_data_receipt",
    );
    if (!reply.ok) {
      done();
      setNotice({ kind: "refused", code: reply.code });
      return;
    }
    const state = form.active ? "active" : "inactive";
    setNotice({
      kind: "done",
      text: `Saved account ${form.code} ${form.name}, version ${reply.value.version}, ${state}.`,
    });
    // The receipt names no account id: the code, unique in the book,
    // finds the saved account so that the next save edits it.
    const listed = await reload();
    const saved = listed?.find((account) => account.code === form.code);
    if (saved !== undefined) {
      setForm(formOf(saved));
    }
    // Released only once the form holds the saved account's id, so that
    // the next save edits it instead of creating it again.
    done();
  };

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void save();
  };

  const startNew = () => {
    setForm(EMPTY_FORM);
    document.getElementById("account-code")?.focus();
  };

  const onScreenKeyDown = (event: KeyboardEvent) => {
    if (!(event.ctrlKey || event.metaKey)) {
      return;
    }
    const key = event.key.toLowerCase();
    if (key !== "s" && key !== "n") {
      return;
    }
    event.preventDefault();
    // A held key repeats; each shortcut acts once per press.
    if (event.repeat) {
      return;
    }
    if (key === "s") {
      void save();
    } else {
      startNew();
    }
  };

  const load = (account: AccountRecord) => {
    setForm(formOf(account));
    setNotice({ kind: "done", text: `Loaded account ${account.code} ${account.name} into the form.` });
    document.getElementById("account-code")?.focus();
  };

  return (
    <main className="screen screen-wide" hidden={!active} onKeyDown={onScreenKeyDown}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Accounts
        </h1>
        <span className="status status-pending">
          {accounts.length} {accounts.length === 1 ? "account" : "accounts"}
        </span>
      </header>
      <p className="summary">
        Enter on a row loads the account into the form. Ctrl+S saves, Ctrl+N starts a new account. An
        account is deactivated, never deleted. On macOS, Option+Tab also stops at checkboxes and buttons.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-labelledby="chart-title">
          <h2 id="chart-title" className="visually-hidden">
            Chart of accounts
          </h2>
          {accounts.length === 0 ? (
            <p className="pane-empty">No accounts yet.</p>
          ) : (
            <table aria-labelledby="chart-title">
              <thead>
                <tr>
                  <th scope="col">Code</th>
                  <th scope="col">Name</th>
                  <th scope="col">Alternate name</th>
                  <th scope="col">Type</th>
                  <th scope="col">Flags</th>
                  <th scope="col">Status</th>
                </tr>
              </thead>
              <tbody>
                {accounts.map((account) => (
                  <tr
                    key={account.account_id}
                    tabIndex={0}
                    className={account.account_id === form.accountId ? "row-action row-current" : "row-action"}
                    onClick={() => load(account)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        load(account);
                      }
                    }}
                  >
                    <th scope="row">{account.code}</th>
                    <td>{account.name}</td>
                    <td>{account.alt_name ?? ""}</td>
                    <td>{TYPE_LABEL[account.type]}</td>
                    <td>{account.flags.map((flag) => FLAG_LABEL[flag]).join(", ")}</td>
                    <td>{account.active ? "Active" : "Inactive"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

      <form className="pane pane-detail" onSubmit={onSubmit} aria-labelledby="account-form-title">
        <div className="pane-body">
        <h2 id="account-form-title">
          {form.accountId === undefined ? "New account" : `Edit account ${form.code}`}
        </h2>
        <div className="fields">
          <label>
            Code
            <input
              id="account-code"
              value={form.code}
              onChange={(event) => edit({ code: event.target.value })}
              autoComplete="off"
              required
            />
          </label>
          <label>
            Name
            <input value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
          </label>
          <label>
            Alternate name
            <input value={form.altName} onChange={(event) => edit({ altName: event.target.value })} autoComplete="off" />
          </label>
          <label>
            Type
            <select value={form.type} onChange={(event) => edit({ type: event.target.value as AccountType })}>
              {TYPES.map((entry) => (
                <option key={entry.value} value={entry.value}>
                  {entry.label}
                </option>
              ))}
            </select>
          </label>
          <label>
            Control kind
            <select value={form.control} onChange={(event) => edit({ control: event.target.value as Control })}>
              {CONTROLS.map((entry) => (
                <option key={entry.value} value={entry.value}>
                  {entry.label}
                </option>
              ))}
            </select>
          </label>
          <label>
            Analysis class
            <select
              value={form.analysisClass}
              onChange={(event) => edit({ analysisClass: event.target.value as AnalysisClass | "" })}
            >
              <option value="">None</option>
              {CLASSES.map((entry) => (
                <option key={entry.value} value={entry.value}>
                  {entry.label}
                </option>
              ))}
            </select>
          </label>
          <label>
            Status
            <select
              id="account-status"
              value={form.active ? "active" : "inactive"}
              onChange={(event) => edit({ active: event.target.value === "active" })}
            >
              <option value="active">Active</option>
              <option value="inactive">Inactive</option>
            </select>
          </label>
        </div>
        <fieldset className="checks">
          <legend>Flags</legend>
          <label>
            <input type="checkbox" checked={form.suspense} onChange={(event) => edit({ suspense: event.target.checked })} />
            Suspense
          </label>
          <label>
            <input
              type="checkbox"
              checked={form.retainedEarnings}
              onChange={(event) => edit({ retainedEarnings: event.target.checked })}
              aria-describedby="equity-only"
            />
            Retained earnings
          </label>
          <label>
            <input
              type="checkbox"
              checked={form.restrictedEquity}
              onChange={(event) => edit({ restrictedEquity: event.target.checked })}
              aria-describedby="equity-only"
            />
            Restricted equity
          </label>
          <p id="equity-only" className="hint">
            Retained earnings and restricted equity apply to Equity accounts only.
          </p>
        </fieldset>
        </div>
        <div className="pane-foot">
          <div className="actions">
            <button type="submit" className="primary" disabled={busy}>
              Save <kbd>Ctrl+S</kbd>
            </button>
            <button type="button" onClick={startNew}>
              New account <kbd>Ctrl+N</kbd>
            </button>
          </div>
        </div>
      </form>
      </div>
    </main>
  );
}
