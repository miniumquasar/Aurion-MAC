import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import { AccountSelect } from "./CreditRiskScreen";
import type { AccountRecord } from "./generated/AccountRecord";
import type { FairValueInput } from "./generated/FairValueInput";
import type { FairValueLevel } from "./generated/FairValueLevel";
import type { FairValuesView } from "./generated/FairValuesView";
import type { FairValueView } from "./generated/FairValueView";
import type { RemeasurementRunView } from "./generated/RemeasurementRunView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const LEVELS: FairValueLevel[] = ["level1", "level2", "level3"];

const LEVEL_LABEL: Record<FairValueLevel, string> = { level1: "Level 1", level2: "Level 2", level3: "Level 3" };

// The kernel refuses more.
const MOST_INPUTS = 20;

// An input as the person types it; the key keeps a row's focus through a removal above it.
type InputForm = FairValueInput & { key: string };

type Form = {
  itemId: string | null;
  version: number | undefined;
  name: string;
  accountId: string;
  measuredOn: string;
  fairValue: string;
  level: FairValueLevel;
  technique: string;
  inputs: InputForm[];
};

function blankInput(): InputForm {
  return { key: crypto.randomUUID(), name: "", value: "", source: "", observable: true, significant: false };
}

function freshForm(): Form {
  return {
    itemId: null,
    version: undefined,
    name: "",
    accountId: "",
    measuredOn: today(),
    fairValue: "",
    level: "level1",
    technique: "",
    inputs: [],
  };
}

function formOf(item: FairValueView): Form {
  return {
    itemId: item.item_id,
    version: item.version,
    name: item.name,
    accountId: item.account_id,
    measuredOn: item.measured_on,
    fairValue: item.fair_value,
    level: item.level,
    technique: item.technique,
    inputs: item.inputs.map((input) => ({ key: crypto.randomUUID(), ...input })),
  };
}

function runWords(run: RemeasurementRunView): string {
  if (run.already_prepared) {
    return "Already prepared for this version.";
  }
  if (run.dry_run) {
    return "Dry run: nothing was written.";
  }
  return run.draft_id === null ? "No difference." : "Draft prepared.";
}

const blank = (text: string) => text.trim() === "";

// The Fair value screen: each measurement with its level, technique and
// inputs, against the measured account's balance in the ledger. A save adds a
// version. Preparing only makes one ordinary journal draft for the Journal
// entry screen; nothing here posts. Every amount, difference and total is the
// kernel's text; the screen computes none of them, and every count is a
// list's length.
export function FairValueScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty register is said only when it is one.
  const [book, setBook] = useState<FairValuesView | undefined>(undefined);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [form, setForm] = useState<Form>(freshForm);
  const [gainLossId, setGainLossId] = useState("");
  const [run, setRun] = useState<RemeasurementRunView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  // Unsaved edits are not the kernel's: a run would use the saved version.
  const [dirty, setDirty] = useState(false);
  const inFlight = useRef(false);
  // Counts the register requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // Raised after a save and a real run, so that the register is read again.
  const [reads, setReads] = useState(0);
  // The id of the element that takes focus after the next render.
  const focusTarget = useRef<string | undefined>(undefined);

  const loadBook = useCallback(async () => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "list_fair_values", args: {} }, "fair_values");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setBook(reply.value);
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

  useEffect(() => {
    if (active) {
      void loadBook();
    }
  }, [active, reads, loadBook]);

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

  const edit = (changes: Partial<Form>) => {
    setDirty(true);
    setForm((current) => ({ ...current, ...changes }));
  };

  const editInput = (key: string, changes: Partial<InputForm>) => {
    setDirty(true);
    setForm((current) => ({
      ...current,
      inputs: current.inputs.map((input) => (input.key === key ? { ...input, ...changes } : input)),
    }));
  };

  const addInput = () => {
    const added = blankInput();
    focusTarget.current = `${added.key}-name`;
    setDirty(true);
    setForm((current) => ({ ...current, inputs: [...current.inputs, added] }));
  };

  const removeInput = (key: string) => {
    focusTarget.current = "fair-value-add-input";
    setDirty(true);
    setForm((current) => ({ ...current, inputs: current.inputs.filter((input) => input.key !== key) }));
  };

  const incomplete =
    [form.name, form.accountId, form.measuredOn, form.fairValue, form.technique].some(blank) ||
    form.inputs.some((input) => blank(input.name) || blank(input.value));

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (incomplete) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_fair_value",
          args: {
            item_id: form.itemId,
            name: form.name,
            account_id: form.accountId,
            measured_on: form.measuredOn,
            fair_value: form.fairValue,
            level: form.level,
            technique: form.technique,
            inputs: form.inputs.map((input) => ({
              name: input.name,
              value: input.value,
              source: input.source,
              observable: input.observable,
              significant: input.significant,
            })),
          },
        },
        "fair_value",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.itemId !== null && reply.value.version === form.version;
      setForm(formOf(reply.value));
      setDirty(false);
      if (unchanged) {
        setNotice({ kind: "done", text: `Nothing changed; ${reply.value.name} stays at version ${reply.value.version}.` });
      } else {
        // What an earlier run found belongs to the earlier version.
        setRun(undefined);
        setNotice({ kind: "done", text: `Saved ${reply.value.name}, version ${reply.value.version}. Nothing is posted.` });
      }
      setReads((count) => count + 1);
    });
  };

  const prepare = (dryRun: boolean) => {
    const { itemId, version } = form;
    if (itemId === null || version === undefined) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "prepare_remeasurement",
          args: { item_id: itemId, version, gain_loss_account_id: gainLossId, dry_run: dryRun },
        },
        "remeasurement_run",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setRun(reply.value);
      setNotice({
        kind: "done",
        text: `Version ${reply.value.version} at ${reply.value.measured_on}: carrying amount ${reply.value.carrying_amount}, fair value ${reply.value.fair_value}, difference ${reply.value.difference}. Nothing is posted.`,
      });
      if (!reply.value.dry_run) {
        setReads((count) => count + 1);
      }
    });
  };

  const startNew = () => {
    setForm(freshForm());
    setDirty(false);
    setRun(undefined);
    document.getElementById("fair-value-name")?.focus();
  };

  const load = (item: FairValueView) => {
    setForm(formOf(item));
    setDirty(false);
    // What a run found belongs to the measurement it ran for.
    setRun(undefined);
    setNotice({ kind: "done", text: `Loaded ${item.name} into the form.` });
    document.getElementById("fair-value-name")?.focus();
  };

  const items = book?.items ?? [];
  const chosen = items.find((item) => item.item_id === form.itemId);
  const inUse = accounts.filter((account) => account.active);
  // The kernel measures an asset or liability account with no flag, and takes the gain or loss to income or expense.
  const measuredAccounts = inUse.filter(
    (account) => (account.type === "asset" || account.type === "liability") && account.flags.length === 0,
  );
  const gainLossAccounts = inUse.filter((account) => account.type === "income" || account.type === "expense");
  // A loaded item's account that is no longer valid stays shown, so the select does not pretend otherwise.
  const chosenAccount = accounts.find((account) => account.account_id === form.accountId);
  const accountLabel = (accountId: string) => {
    const account = accounts.find((candidate) => candidate.account_id === accountId);
    return account === undefined ? accountId : `${account.code} ${account.name}`;
  };
  const notReady = busy || form.itemId === null || form.version === undefined || gainLossId === "" || dirty;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Fair value
        </h1>
        <AccountSelect
          label="Gain or loss account"
          accounts={gainLossAccounts}
          value={gainLossId}
          disabled={busy}
          onChange={(accountId) => {
            setGainLossId(accountId);
            setRun(undefined);
          }}
        />
        <button type="button" onClick={() => prepare(true)} disabled={notReady}>
          Dry run
        </button>
        <button type="button" className="primary" onClick={() => prepare(false)} disabled={notReady}>
          Prepare the remeasurement draft
        </button>
      </header>
      <p className="summary">
        Preparing makes one journal draft for the version in the form; a person posts it on the Journal entry screen.
      </p>
      <Notices notice={notice} />
      {run === undefined ? null : <p className="summary">{runWords(run)}</p>}

      {book === undefined ? null : (
        <dl className="stats" aria-label="The measurements in total">
          <div className="stat">
            <dt>Items</dt>
            <dd>{items.length}</dd>
          </div>
          {LEVELS.map((level) => (
            <div key={level} className="stat">
              <dt>{LEVEL_LABEL[level]}</dt>
              <dd>{items.filter((item) => item.level === level).length}</dd>
            </div>
          ))}
          <div className="stat stat-key">
            <dt>Total difference</dt>
            <dd>{book.total_difference}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="fair-value-register-title">
          <div className="pane-body">
            <h2 id="fair-value-register-title">
              Register <span className="count">{items.length}</span>
            </h2>
            {book !== undefined && items.length === 0 ? (
              <p className="pane-empty">No measurements yet. Record the first one in the form.</p>
            ) : null}
            <div className="actions">
              <button type="button" onClick={startNew}>
                New measurement
              </button>
            </div>
          </div>
          {items.length === 0 ? null : (
            <table aria-labelledby="fair-value-register-title">
              <thead>
                <tr>
                  <th scope="col">Item</th>
                  <th scope="col">Account</th>
                  <th scope="col">Measured on</th>
                  <th scope="col">Level</th>
                  <th scope="col" className="amount">
                    Fair value
                  </th>
                  <th scope="col" className="amount">
                    Carrying amount
                  </th>
                  <th scope="col" className="amount">
                    Difference
                  </th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {items.map((item) => (
                  <tr
                    key={item.item_id}
                    tabIndex={0}
                    className={item.item_id === form.itemId ? "row-action row-current" : "row-action"}
                    aria-label={`Measurement ${item.name}, ${LEVEL_LABEL[item.level]}: fair value ${item.fair_value}, difference ${item.difference}. Press Enter to load it into the form.`}
                    onClick={() => load(item)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        load(item);
                      }
                    }}
                  >
                    <th scope="row">{item.name}</th>
                    <td>{accountLabel(item.account_id)}</td>
                    <td>{item.measured_on}</td>
                    <td>
                      <span className={item.level === "level3" ? "chip" : "chip chip-outline"}>{LEVEL_LABEL[item.level]}</span>
                    </td>
                    <td className="amount">{item.fair_value}</td>
                    <td className="amount">{item.carrying_amount}</td>
                    <td className="amount">{item.difference}</td>
                    <td>
                      <span className="count">{item.version}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The measurement in the form">
          <form onSubmit={save} aria-labelledby="fair-value-form-title">
            <div className="pane-body">
              <h2 id="fair-value-form-title">{form.itemId === null ? "New measurement" : `${form.name}, version ${form.version}`}</h2>
              <div className="fields">
                <label className="wide">
                  Name
                  <input id="fair-value-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
                </label>
                <label>
                  Measured account
                  <select value={form.accountId} onChange={(event) => edit({ accountId: event.target.value })} required>
                    <option value="">Choose an account</option>
                    {measuredAccounts.map((account) => (
                      <option key={account.account_id} value={account.account_id}>
                        {account.code} {account.name}
                      </option>
                    ))}
                    {chosenAccount === undefined || measuredAccounts.includes(chosenAccount) ? null : (
                      <option value={chosenAccount.account_id}>
                        {chosenAccount.code} {chosenAccount.name} (no longer valid)
                      </option>
                    )}
                  </select>
                </label>
                <label>
                  Measurement date
                  <input
                    value={form.measuredOn}
                    onChange={(event) => edit({ measuredOn: event.target.value })}
                    placeholder="YYYY-MM-DD"
                    autoComplete="off"
                    inputMode="numeric"
                    required
                  />
                </label>
                <label>
                  Fair value
                  <input
                    className="amount"
                    value={form.fairValue}
                    onChange={(event) => edit({ fairValue: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    required
                  />
                </label>
                <label>
                  Level
                  <select value={form.level} onChange={(event) => edit({ level: event.target.value as FairValueLevel })}>
                    {LEVELS.map((level) => (
                      <option key={level} value={level}>
                        {LEVEL_LABEL[level]}
                      </option>
                    ))}
                  </select>
                </label>
                <label className="wide">
                  Valuation technique
                  <input value={form.technique} onChange={(event) => edit({ technique: event.target.value })} autoComplete="off" required />
                </label>
              </div>
              <h2 id="fair-value-inputs-title">
                Inputs <span className="count">{form.inputs.length}</span>
              </h2>
              {form.inputs.length === 0 ? (
                <p className="pane-empty">No inputs. Add each input the technique uses.</p>
              ) : (
                <table className="grid" aria-labelledby="fair-value-inputs-title">
                  <thead>
                    <tr>
                      <th scope="col">Name</th>
                      <th scope="col">Value</th>
                      <th scope="col">Source</th>
                      <th scope="col">Observable</th>
                      <th scope="col">Significant</th>
                      <th scope="col">
                        <span className="visually-hidden">Remove</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {form.inputs.map((input, index) => (
                      <tr key={input.key}>
                        <td>
                          <input
                            id={`${input.key}-name`}
                            value={input.name}
                            onChange={(event) => editInput(input.key, { name: event.target.value })}
                            aria-label={`Name of input ${index + 1}`}
                            autoComplete="off"
                            required
                          />
                        </td>
                        <td>
                          <input
                            value={input.value}
                            onChange={(event) => editInput(input.key, { value: event.target.value })}
                            aria-label={`Value of input ${index + 1}`}
                            autoComplete="off"
                            required
                          />
                        </td>
                        <td>
                          <input
                            value={input.source}
                            onChange={(event) => editInput(input.key, { source: event.target.value })}
                            aria-label={`Source of input ${index + 1}`}
                            autoComplete="off"
                          />
                        </td>
                        <td>
                          <input
                            type="checkbox"
                            checked={input.observable}
                            onChange={(event) => editInput(input.key, { observable: event.target.checked })}
                            aria-label={`Input ${index + 1} is observable`}
                          />
                        </td>
                        <td>
                          <input
                            type="checkbox"
                            checked={input.significant}
                            onChange={(event) => editInput(input.key, { significant: event.target.checked })}
                            aria-label={`Input ${index + 1} is significant`}
                          />
                        </td>
                        <td>
                          <button type="button" aria-label={`Remove input ${index + 1}`} onClick={() => removeInput(input.key)}>
                            Remove
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
            <div className="pane-foot">
              <div className="actions">
                <button id="fair-value-add-input" type="button" onClick={addInput} disabled={form.inputs.length >= MOST_INPUTS}>
                  Add input
                </button>
                <button type="submit" className="primary" disabled={busy || incomplete}>
                  Save as a new version
                </button>
              </div>
            </div>
          </form>
          {chosen === undefined ? null : (
            <>
              <div className="pane-body">
                <h2 id="fair-value-result-title">Result at {chosen.measured_on}</h2>
              </div>
              <table aria-labelledby="fair-value-result-title">
                <tbody>
                  <tr>
                    <th scope="row">Carrying amount</th>
                    <td className="amount">{chosen.carrying_amount}</td>
                  </tr>
                  <tr>
                    <th scope="row">Fair value</th>
                    <td className="amount">{chosen.fair_value}</td>
                  </tr>
                  <tr>
                    <th scope="row">Difference</th>
                    <td className="amount">{chosen.difference}</td>
                  </tr>
                  <tr>
                    <th scope="row">Draft</th>
                    <td>
                      {chosen.draft_id === null ? (
                        <span className="status status-pending">Not yet</span>
                      ) : (
                        <span className="status status-pass">Draft prepared</span>
                      )}
                    </td>
                  </tr>
                </tbody>
              </table>
              {chosen.reconciliation === null ? null : (
                <>
                  <div className="pane-body">
                    <h2 id="fair-value-reconciliation-title">Level 3 reconciliation</h2>
                  </div>
                  <table aria-labelledby="fair-value-reconciliation-title">
                    <tbody>
                      <tr>
                        <th scope="row">Opening ({chosen.reconciliation.opening_on ?? "No earlier level 3"})</th>
                        <td className="amount">{chosen.reconciliation.opening}</td>
                      </tr>
                      <tr>
                        <th scope="row">Change</th>
                        <td className="amount">{chosen.reconciliation.change}</td>
                      </tr>
                      <tr>
                        <th scope="row">Closing</th>
                        <td className="amount">{chosen.reconciliation.closing}</td>
                      </tr>
                    </tbody>
                  </table>
                </>
              )}
            </>
          )}
        </aside>
      </div>
    </main>
  );
}
