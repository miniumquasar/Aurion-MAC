import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { RoundingLevel } from "./generated/RoundingLevel";
import type { RoundingMode } from "./generated/RoundingMode";
import type { TaxCodeRecord } from "./generated/TaxCodeRecord";
import type { TaxCodeState } from "./generated/TaxCodeState";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const MODES: { value: RoundingMode; label: string }[] = [
  { value: "half_up", label: "Half up (a midpoint goes away from zero)" },
  { value: "half_even", label: "Half even (a midpoint goes to the even neighbour)" },
  { value: "down", label: "Down (toward zero)" },
  { value: "up", label: "Up (away from zero)" },
  { value: "floor", label: "Floor (toward negative infinity)" },
  { value: "ceiling", label: "Ceiling (toward positive infinity)" },
];

const LEVELS: { value: RoundingLevel; label: string }[] = [
  { value: "line", label: "Line (each line is rounded)" },
  { value: "document", label: "Document (the tax per code is rounded, then split over its lines)" },
];

// The rounding mode and level have no default: "" means the person has not
// chosen yet, and Save refuses until both are chosen.
type Form = {
  taxCodeId: string | undefined;
  name: string;
  rate: string;
  outputAccount: string;
  inputAccount: string;
  recoverablePercent: string;
  mode: RoundingMode | "";
  level: RoundingLevel | "";
  state: TaxCodeState;
};

const EMPTY_FORM: Form = {
  taxCodeId: undefined,
  name: "",
  rate: "",
  outputAccount: "",
  inputAccount: "",
  recoverablePercent: "100",
  mode: "",
  level: "",
  state: "active",
};

function formOf(code: TaxCodeRecord): Form {
  return {
    taxCodeId: code.tax_code_id,
    name: code.name,
    rate: code.rate,
    outputAccount: code.output_account,
    inputAccount: code.input_account,
    recoverablePercent: code.recoverable_percent,
    mode: code.rounding_mode,
    level: code.rounding_level,
    state: code.state,
  };
}

// The Tax codes screen: the manual flat-rate codes, and one form that creates
// a code or saves a new version of the one loaded into it. The rate is typed
// as a decimal, 0.20 for twenty percent. A code is retired, never deleted.
export function TaxCodesScreen({ active, titleId }: ScreenProps) {
  const [codes, setCodes] = useState<TaxCodeRecord[]>([]);
  const [taxAccounts, setTaxAccounts] = useState<AccountRecord[]>([]);
  const [form, setForm] = useState<Form>(EMPTY_FORM);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_tax_codes", args: {} }, "tax_code_list");
    if (reply.ok) {
      setCodes(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code });
    }
    const accounts = await send({ command: "list_accounts", args: {} }, "account_list");
    if (accounts.ok) {
      setTaxAccounts(accounts.value.filter((account) => account.flags.includes("control_tax")));
    }
    return reply.ok ? reply.value : undefined;
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const edit = (changes: Partial<Form>) => setForm((current) => ({ ...current, ...changes }));

  const save = async () => {
    if (inFlight.current) {
      return;
    }
    if (form.mode === "" || form.level === "") {
      setNotice({ kind: "refused", code: "RoundingNotChosen" });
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
        command: "save_tax_code",
        args: {
          tax_code_id: form.taxCodeId,
          name: form.name,
          rate: form.rate,
          output_account: form.outputAccount,
          input_account: form.inputAccount,
          recoverable_percent: form.recoverablePercent,
          rounding_mode: form.mode,
          rounding_level: form.level,
          state: form.state,
        },
      },
      "master_data_receipt",
    );
    if (!reply.ok) {
      done();
      setNotice({ kind: "refused", code: reply.code });
      return;
    }
    setNotice({ kind: "done", text: `Saved tax code ${form.name}, version ${reply.value.version}, ${form.state}.` });
    const listed = await reload();
    const id = reply.value.object_ref.replace("tax_code:", "");
    const saved = listed?.find((code) => code.tax_code_id === id);
    if (saved !== undefined) {
      setForm(formOf(saved));
    }
    done();
  };

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void save();
  };

  const startNew = () => {
    setForm(EMPTY_FORM);
    document.getElementById("tax-code-name")?.focus();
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
    if (event.repeat) {
      return;
    }
    if (key === "s") {
      void save();
    } else {
      startNew();
    }
  };

  const load = (code: TaxCodeRecord) => {
    setForm(formOf(code));
    setNotice({ kind: "done", text: `Loaded tax code ${code.name} into the form.` });
    document.getElementById("tax-code-name")?.focus();
  };

  const accountName = (id: string) => {
    const account = taxAccounts.find((entry) => entry.account_id === id);
    return account === undefined ? id : `${account.code} ${account.name}`;
  };

  const accountOptions = taxAccounts.map((account) => (
    <option key={account.account_id} value={account.account_id}>
      {account.code} {account.name}
    </option>
  ));

  return (
    <main className="screen screen-wide" hidden={!active} onKeyDown={onScreenKeyDown}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Tax codes
        </h1>
      </header>
      <p className="summary">
        A manual tax code has a flat rate, typed as a decimal: 0.20 is twenty percent. Choose the rounding
        mode and level; there is no default. Enter on a row loads the code into the form. Ctrl+S saves, Ctrl+N
        starts a new code. A code is retired, never deleted.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-labelledby="tax-codes-title">
          <div className="pane-body">
            <h2 id="tax-codes-title">
              Tax codes <span className="count">{codes.length}</span>
            </h2>
            {codes.length === 0 ? <p className="pane-empty">No tax codes yet.</p> : null}
          </div>
          {codes.length === 0 ? null : (
            <table aria-labelledby="tax-codes-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Rate</th>
                  <th scope="col">Output account</th>
                  <th scope="col">Rounding</th>
                  <th scope="col">Status</th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {codes.map((code) => (
                  <tr
                    key={code.tax_code_id}
                    tabIndex={0}
                    className={code.tax_code_id === form.taxCodeId ? "row-action row-current" : "row-action"}
                    onClick={() => load(code)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        load(code);
                      }
                    }}
                  >
                    <th scope="row">{code.name}</th>
                    <td>{code.rate}</td>
                    <td>{accountName(code.output_account)}</td>
                    <td>
                      {code.rounding_mode.replace("_", " ")}, {code.rounding_level}
                    </td>
                    <td>
                      <span className={code.state === "active" ? "status status-pass" : "status status-pending"}>
                        {code.state === "active" ? "Active" : "Retired"}
                      </span>
                    </td>
                    <td>{code.version}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The tax code in the form">
          <form className="pane-body" onSubmit={onSubmit} aria-labelledby="tax-code-form-title">
            <h2 id="tax-code-form-title">{form.taxCodeId === undefined ? "New tax code" : `Edit tax code ${form.name}`}</h2>
            <div className="fields">
              <label>
                Name
                <input
                  id="tax-code-name"
                  value={form.name}
                  onChange={(event) => edit({ name: event.target.value })}
                  autoComplete="off"
                  required
                />
              </label>
              <label>
                Rate
                <input
                  value={form.rate}
                  onChange={(event) => edit({ rate: event.target.value })}
                  autoComplete="off"
                  placeholder="0.20"
                  required
                />
              </label>
              <label>
                Output tax account
                <select value={form.outputAccount} onChange={(event) => edit({ outputAccount: event.target.value })} required>
                  <option value="">Choose an account</option>
                  {accountOptions}
                </select>
              </label>
              <label>
                Input tax account
                <select value={form.inputAccount} onChange={(event) => edit({ inputAccount: event.target.value })} required>
                  <option value="">Choose an account</option>
                  {accountOptions}
                </select>
              </label>
              <label>
                Recoverable percent
                <input
                  value={form.recoverablePercent}
                  onChange={(event) => edit({ recoverablePercent: event.target.value })}
                  autoComplete="off"
                  required
                />
              </label>
              <label>
                Rounding mode
                <select value={form.mode} onChange={(event) => edit({ mode: event.target.value as RoundingMode | "" })} required>
                  <option value="">Choose a mode</option>
                  {MODES.map((mode) => (
                    <option key={mode.value} value={mode.value}>
                      {mode.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Rounding level
                <select value={form.level} onChange={(event) => edit({ level: event.target.value as RoundingLevel | "" })} required>
                  <option value="">Choose a level</option>
                  {LEVELS.map((level) => (
                    <option key={level.value} value={level.value}>
                      {level.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Status
                <select value={form.state} onChange={(event) => edit({ state: event.target.value as TaxCodeState })}>
                  <option value="active">Active</option>
                  <option value="retired">Retired</option>
                </select>
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy}>
                Save <kbd>Ctrl+S</kbd>
              </button>
              <button type="button" onClick={startNew}>
                New tax code <kbd>Ctrl+N</kbd>
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
