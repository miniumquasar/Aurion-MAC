import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import { AccountSelect } from "./FixedAssetsScreen";
import type { AccountRecord } from "./generated/AccountRecord";
import type { ContactRecord } from "./generated/ContactRecord";
import type { ObligationArgs } from "./generated/ObligationArgs";
import type { RecognitionMethod } from "./generated/RecognitionMethod";
import type { RecognitionRunView } from "./generated/RecognitionRunView";
import type { RevenueContractsView } from "./generated/RevenueContractsView";
import type { RevenueContractView } from "./generated/RevenueContractView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// An obligation as the person types it: every figure is text the kernel reads.
// The dates of both methods are kept, so a change of method and back loses none.
type ObligationForm = {
  key: string;
  description: string;
  price: string;
  kind: RecognitionMethod["kind"];
  from: string;
  to: string;
  on: string;
  deferredAccountId: string;
  revenueAccountId: string;
};

type Form = {
  contractId: string | null;
  version: number | undefined;
  name: string;
  customerId: string;
  start: string;
  obligations: ObligationForm[];
};

function blankObligation(): ObligationForm {
  return {
    key: crypto.randomUUID(),
    description: "",
    price: "",
    kind: "straight_line",
    from: "",
    to: "",
    on: "",
    deferredAccountId: "",
    revenueAccountId: "",
  };
}

function freshForm(): Form {
  return { contractId: null, version: undefined, name: "", customerId: "", start: today(), obligations: [blankObligation()] };
}

function obligationOf(saved: ObligationArgs): ObligationForm {
  const method = saved.method;
  return {
    key: crypto.randomUUID(),
    description: saved.description,
    price: saved.price,
    kind: method.kind,
    from: method.kind === "straight_line" ? method.start : "",
    to: method.kind === "straight_line" ? method.end : "",
    on: method.kind === "point_in_time" ? method.date : "",
    deferredAccountId: saved.deferred_account_id,
    revenueAccountId: saved.revenue_account_id,
  };
}

function formOf(contract: RevenueContractView): Form {
  return {
    contractId: contract.contract_id,
    version: contract.version,
    name: contract.name,
    customerId: contract.customer_id,
    start: contract.start,
    obligations: contract.obligations.map(obligationOf),
  };
}

function argsOf(obligation: ObligationForm): ObligationArgs {
  return {
    description: obligation.description,
    price: obligation.price,
    method:
      obligation.kind === "straight_line"
        ? { kind: "straight_line", start: obligation.from, end: obligation.to }
        : { kind: "point_in_time", date: obligation.on },
    deferred_account_id: obligation.deferredAccountId,
    revenue_account_id: obligation.revenueAccountId,
  };
}

const blank = (text: string) => text.trim() === "";

// The Revenue recognition screen: contracts with a customer, each with its
// performance obligations and the schedule that recognises them. A save adds
// a version. Preparing only makes ordinary journal drafts for the Journal
// entry screen; nothing here posts. Every amount and total is the kernel's
// text; the screen computes none of them, and every count is a list's length.
export function RevenueRecognitionScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty book is said only when it is one.
  const [book, setBook] = useState<RevenueContractsView | undefined>(undefined);
  // The contract the schedule in the book belongs to.
  const [scheduleOf, setScheduleOf] = useState<string | null>(null);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [form, setForm] = useState<Form>(freshForm);
  const [asAt, setAsAt] = useState(today);
  const [run, setRun] = useState<RecognitionRunView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the book requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // Raised after a save and a real run, so that the book is read again.
  const [reads, setReads] = useState(0);
  // The id of the element that takes focus after the next render.
  const focusTarget = useRef<string | undefined>(undefined);

  const loadBook = useCallback(async (contractId: string | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "list_revenue_contracts", args: { schedule_of: contractId } }, "revenue_contracts");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setBook(reply.value);
    setScheduleOf(contractId);
    // Once a draft exists the kernel holds the obligations' count, prices,
    // methods and dates fixed: the form shows them as saved.
    const fixed = reply.value.contracts.find((contract) => contract.contract_id === contractId && contract.locked);
    if (fixed !== undefined) {
      setForm((current) =>
        current.contractId === fixed.contract_id
          ? {
              ...current,
              obligations: fixed.obligations.map((saved, index) => {
                const held = obligationOf(saved);
                const typed = current.obligations[index];
                return typed === undefined
                  ? held
                  : {
                      ...held,
                      key: typed.key,
                      description: typed.description,
                      deferredAccountId: typed.deferredAccountId,
                      revenueAccountId: typed.revenueAccountId,
                    };
              }),
            }
          : current,
      );
    }
  }, []);

  useEffect(() => {
    if (!active) {
      return;
    }
    void (async () => {
      const [accountReply, contactReply] = await Promise.all([
        send({ command: "list_accounts", args: {} }, "account_list"),
        send({ command: "list_contacts", args: {} }, "contact_list"),
      ]);
      if (accountReply.ok) {
        setAccounts(accountReply.value);
      }
      if (contactReply.ok) {
        setContacts(contactReply.value);
      }
    })();
  }, [active]);

  // The book, with the schedule of the contract in the form, is read on
  // activation, on a choice of contract, and after a save and a real run.
  useEffect(() => {
    if (active) {
      void loadBook(form.contractId);
    }
  }, [active, form.contractId, reads, loadBook]);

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

  const edit = (changes: Partial<Form>) => setForm((current) => ({ ...current, ...changes }));

  const editObligation = (key: string, changes: Partial<ObligationForm>) =>
    setForm((current) => ({
      ...current,
      obligations: current.obligations.map((obligation) => (obligation.key === key ? { ...obligation, ...changes } : obligation)),
    }));

  const addObligation = () => {
    const added = blankObligation();
    focusTarget.current = `${added.key}-description`;
    setForm((current) => ({ ...current, obligations: [...current.obligations, added] }));
  };

  const removeObligation = (key: string) => {
    focusTarget.current = "revenue-add-obligation";
    setForm((current) => ({ ...current, obligations: current.obligations.filter((obligation) => obligation.key !== key) }));
  };

  const incomplete =
    [form.name, form.customerId, form.start].some(blank) ||
    form.obligations.some((obligation) =>
      [
        obligation.description,
        obligation.price,
        obligation.deferredAccountId,
        obligation.revenueAccountId,
        ...(obligation.kind === "straight_line" ? [obligation.from, obligation.to] : [obligation.on]),
      ].some(blank),
    );

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (incomplete) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_revenue_contract",
          args: {
            contract_id: form.contractId,
            name: form.name,
            customer_id: form.customerId,
            start: form.start,
            obligations: form.obligations.map(argsOf),
          },
        },
        "revenue_contract",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.contractId !== null && reply.value.version === form.version;
      setForm(formOf(reply.value));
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

  const prepare = (dryRun: boolean) =>
    guarded(async () => {
      const reply = await send({ command: "prepare_recognition", args: { as_at: asAt, dry_run: dryRun } }, "recognition_run");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setRun(reply.value);
      const prepared = reply.value.due.filter((due) => due.draft_id !== null).length;
      setNotice({
        kind: "done",
        text: reply.value.dry_run
          ? `Dry run as at ${reply.value.as_at}: ${reply.value.due.length} draft(s) are due. Nothing was written.`
          : prepared === 0
            ? `Nothing was due as at ${reply.value.as_at}, so no draft was prepared.`
            : `Prepared ${prepared} draft(s). Nothing is posted: they wait on the Journal entry screen for a person to post each one.`,
      });
      if (!reply.value.dry_run) {
        setReads((count) => count + 1);
      }
    });

  const startNew = () => {
    setForm(freshForm());
    document.getElementById("revenue-name")?.focus();
  };

  const load = (contract: RevenueContractView) => {
    setForm(formOf(contract));
    setNotice({ kind: "done", text: `Loaded ${contract.name} into the form.` });
    document.getElementById("revenue-name")?.focus();
  };

  const contracts = book?.contracts ?? [];
  const locked = contracts.some((contract) => contract.contract_id === form.contractId && contract.locked);
  // A schedule read for another contract is not this one's.
  const schedule = book !== undefined && scheduleOf === form.contractId ? book.schedule : [];
  // The active customers, and the one already chosen when it is archived.
  const customers = contacts.filter((contact) => contact.state === "active");
  const chosenCustomer = contacts.find((contact) => contact.contact_id === form.customerId);

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Revenue recognition
        </h1>
        <label className="page-head-field">
          As at
          <input
            value={asAt}
            onChange={(event) => setAsAt(event.target.value)}
            placeholder="YYYY-MM-DD"
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
        <button type="button" onClick={() => void prepare(true)} disabled={busy || asAt.trim() === ""}>
          Dry run
        </button>
        <button type="button" className="primary" onClick={() => void prepare(false)} disabled={busy || asAt.trim() === ""}>
          Prepare the recognition drafts
        </button>
      </header>
      <p className="summary">
        Nothing is posted here: a person posts each draft on the Journal entry screen. Recognised to date and remaining
        count prepared drafts, posted or not.
      </p>
      <Notices notice={notice} />

      {book === undefined ? null : (
        <dl className="stats" aria-label="The contracts in total">
          <div className="stat">
            <dt>Contracts</dt>
            <dd>{contracts.length}</dd>
          </div>
          <div className="stat">
            <dt>Price</dt>
            <dd>{book.total_price}</dd>
          </div>
          <div className="stat">
            <dt>Recognised to date</dt>
            <dd>{book.total_recognised}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Remaining</dt>
            <dd>{book.total_remaining}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="revenue-contracts-title">
          <div className="pane-body">
            <h2 id="revenue-contracts-title">
              Contracts <span className="count">{contracts.length}</span>
            </h2>
            {book !== undefined && contracts.length === 0 ? (
              <p className="pane-empty">No contracts yet. Record the first one in the form.</p>
            ) : null}
            <div className="actions">
              <button type="button" onClick={startNew}>
                New contract
              </button>
            </div>
          </div>
          {contracts.length === 0 ? null : (
            <table aria-labelledby="revenue-contracts-title">
              <thead>
                <tr>
                  <th scope="col">Contract</th>
                  <th scope="col">Customer</th>
                  <th scope="col">Start</th>
                  <th scope="col" className="amount">
                    Price
                  </th>
                  <th scope="col" className="amount">
                    Recognised
                  </th>
                  <th scope="col" className="amount">
                    Remaining
                  </th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {contracts.map((contract) => (
                  <tr
                    key={contract.contract_id}
                    tabIndex={0}
                    className={contract.contract_id === form.contractId ? "row-action row-current" : "row-action"}
                    aria-label={`Contract ${contract.name} with ${contract.customer_name}: price ${contract.price}, remaining ${contract.remaining}. Press Enter to load it into the form and show its schedule.`}
                    onClick={() => load(contract)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        load(contract);
                      }
                    }}
                  >
                    <th scope="row">{contract.name}</th>
                    <td>{contract.customer_name}</td>
                    <td>{contract.start}</td>
                    <td className="amount">{contract.price}</td>
                    <td className="amount">{contract.recognised}</td>
                    <td className="amount">{contract.remaining}</td>
                    <td>
                      <span className="count">{contract.version}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {run === undefined ? null : (
            <>
              <div className="pane-body">
                <h2 id="revenue-due-title">
                  {run.dry_run ? "Due" : "Drafts prepared"} as at {run.as_at} <span className="count">{run.due.length}</span>
                </h2>
                <p className="summary">
                  {run.dry_run
                    ? "Dry run: nothing was written."
                    : run.due.length === 0
                      ? "Nothing was due, so no draft was prepared."
                      : "Drafts prepared. Post them on the Journal entry screen."}
                </p>
                {run.capped.map((name, index) => (
                  <p key={`${index}:${name}`} className="summary">
                    More are due for {name}. {run.dry_run ? "A run prepares the earliest 24." : "Run again to prepare the next 24."}
                  </p>
                ))}
              </div>
              {run.due.length === 0 ? null : (
                <table aria-labelledby="revenue-due-title">
                  <thead>
                    <tr>
                      <th scope="col">Contract</th>
                      <th scope="col">Obligation</th>
                      <th scope="col">Date</th>
                      <th scope="col" className="amount">
                        Amount
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {run.due.map((due) => (
                      <tr key={`${due.contract_id}:${due.obligation}:${due.date}`}>
                        <th scope="row">{due.name}</th>
                        <td>{`${due.obligation}. ${due.description}`}</td>
                        <td>{due.date}</td>
                        <td className="amount">{due.amount}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The contract in the form">
          <form className="pane-body" onSubmit={save} aria-labelledby="revenue-form-title">
            <h2 id="revenue-form-title">{form.contractId === null ? "New contract" : `${form.name}, version ${form.version}`}</h2>
            <div className="fields">
              <label className="wide">
                Name
                <input id="revenue-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
              </label>
              <label>
                Customer
                <select value={form.customerId} onChange={(event) => edit({ customerId: event.target.value })} required>
                  <option value="">Choose a customer</option>
                  {customers.map((contact) => (
                    <option key={contact.contact_id} value={contact.contact_id}>
                      {contact.name}
                    </option>
                  ))}
                  {chosenCustomer === undefined || chosenCustomer.state === "active" ? null : (
                    <option value={chosenCustomer.contact_id}>{chosenCustomer.name} (archived)</option>
                  )}
                </select>
              </label>
              <label>
                Contract start
                <input
                  value={form.start}
                  onChange={(event) => edit({ start: event.target.value })}
                  placeholder="YYYY-MM-DD"
                  autoComplete="off"
                  inputMode="numeric"
                  required
                />
              </label>
              <p id="revenue-fixed-hint" className="hint">
                Prices, methods and dates are fixed once a draft exists.
              </p>
            </div>
            {form.obligations.map((obligation, index) => (
              <fieldset key={obligation.key} className="fields">
                <legend>Obligation {index + 1}</legend>
                <label className="wide">
                  Description
                  <input
                    id={`${obligation.key}-description`}
                    value={obligation.description}
                    onChange={(event) => editObligation(obligation.key, { description: event.target.value })}
                    autoComplete="off"
                    required
                  />
                </label>
                <label>
                  Transaction price
                  <input
                    className="amount"
                    value={obligation.price}
                    onChange={(event) => editObligation(obligation.key, { price: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    aria-describedby="revenue-fixed-hint"
                    disabled={locked}
                    required
                  />
                </label>
                <label>
                  Method
                  <select
                    value={obligation.kind}
                    onChange={(event) =>
                      editObligation(obligation.key, { kind: event.target.value === "point_in_time" ? "point_in_time" : "straight_line" })
                    }
                    aria-describedby="revenue-fixed-hint"
                    disabled={locked}
                  >
                    <option value="straight_line">Over time, straight line</option>
                    <option value="point_in_time">At a point in time</option>
                  </select>
                </label>
                {obligation.kind === "straight_line" ? (
                  <>
                    <label>
                      From
                      <input
                        value={obligation.from}
                        onChange={(event) => editObligation(obligation.key, { from: event.target.value })}
                        placeholder="YYYY-MM-DD"
                        autoComplete="off"
                        inputMode="numeric"
                        aria-describedby="revenue-fixed-hint"
                        disabled={locked}
                        required
                      />
                    </label>
                    <label>
                      To
                      <input
                        value={obligation.to}
                        onChange={(event) => editObligation(obligation.key, { to: event.target.value })}
                        placeholder="YYYY-MM-DD"
                        autoComplete="off"
                        inputMode="numeric"
                        aria-describedby="revenue-fixed-hint"
                        disabled={locked}
                        required
                      />
                    </label>
                  </>
                ) : (
                  <label>
                    On
                    <input
                      value={obligation.on}
                      onChange={(event) => editObligation(obligation.key, { on: event.target.value })}
                      placeholder="YYYY-MM-DD"
                      autoComplete="off"
                      inputMode="numeric"
                      aria-describedby="revenue-fixed-hint"
                      disabled={locked}
                      required
                    />
                  </label>
                )}
                <AccountSelect
                  label="Deferred revenue account"
                  type="liability"
                  accounts={accounts}
                  value={obligation.deferredAccountId}
                  onChange={(deferredAccountId) => editObligation(obligation.key, { deferredAccountId })}
                />
                <AccountSelect
                  label="Revenue account"
                  type="income"
                  accounts={accounts}
                  value={obligation.revenueAccountId}
                  onChange={(revenueAccountId) => editObligation(obligation.key, { revenueAccountId })}
                />
                {form.obligations.length === 1 ? null : (
                  <button type="button" onClick={() => removeObligation(obligation.key)} disabled={locked}>
                    Remove obligation {index + 1}
                  </button>
                )}
              </fieldset>
            ))}
            <div className="actions">
              <button id="revenue-add-obligation" type="button" onClick={addObligation} disabled={locked}>
                Add obligation
              </button>
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
          </form>
          {schedule.length === 0 ? null : (
            <>
              <div className="pane-body">
                <h2 id="revenue-schedule-title">
                  Recognition schedule <span className="count">{schedule.length}</span>
                </h2>
              </div>
              <table aria-labelledby="revenue-schedule-title">
                <thead>
                  <tr>
                    <th scope="col">Obligation</th>
                    <th scope="col">Date</th>
                    <th scope="col" className="amount">
                      Amount
                    </th>
                    <th scope="col">Draft</th>
                  </tr>
                </thead>
                <tbody>
                  {schedule.map((row) => (
                    <tr key={`${row.obligation}:${row.date}`}>
                      <td>{`${row.obligation}. ${row.description}`}</td>
                      <td>{row.date}</td>
                      <td className="amount">{row.amount}</td>
                      <td>
                        {row.draft_id === null ? (
                          <span className="status status-pending">Not yet</span>
                        ) : (
                          <span className="status status-pass">Draft prepared</span>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </>
          )}
        </aside>
      </div>
    </main>
  );
}
