import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ContactRecord } from "./generated/ContactRecord";
import type { RangeOutcome } from "./generated/RangeOutcome";
import type { TestedMeasure } from "./generated/TestedMeasure";
import type { TransferPricingMethod } from "./generated/TransferPricingMethod";
import type { TransferPricingRecord } from "./generated/TransferPricingRecord";
import type { TransferPricingTransaction } from "./generated/TransferPricingTransaction";
import type { TransferPricingView } from "./generated/TransferPricingView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const TRANSACTION_LABEL: Record<TransferPricingTransaction, string> = {
  goods: "Goods",
  services: "Services",
  royalties: "Royalties",
  financing: "Financing",
};
const TRANSACTIONS = Object.keys(TRANSACTION_LABEL) as TransferPricingTransaction[];

const METHOD_LABEL: Record<TransferPricingMethod, string> = {
  comparable_uncontrolled_price: "Comparable uncontrolled price",
  cost_plus: "Cost plus",
  resale_price: "Resale price",
  transactional_net_margin: "Transactional net margin",
  profit_split: "Profit split",
};
const METHODS = Object.keys(METHOD_LABEL) as TransferPricingMethod[];

const MEASURE_LABEL: Record<TestedMeasure, string> = { markup_on_cost: "Markup on cost", gross_margin: "Gross margin" };

const OUTCOME_LABEL: Record<RangeOutcome, string> = { within: "Within", below: "Below", above: "Above", not_computable: "Not computable" };
const OUTCOME_CLASS: Record<RangeOutcome, string> = {
  within: "status status-pass",
  below: "status status-fail",
  above: "status status-fail",
  not_computable: "status status-pending",
};

// The policy in the editor; policyId null is a new policy.
type Form = {
  policyId: string | null;
  version: number | undefined;
  name: string;
  contactId: string;
  transaction: TransferPricingTransaction;
  method: TransferPricingMethod;
  lower: string;
  upper: string;
  effectiveFrom: string;
  effectiveTo: string;
  evidence: string;
};

function freshForm(): Form {
  return {
    policyId: null,
    version: undefined,
    name: "",
    contactId: "",
    transaction: "goods",
    method: "cost_plus",
    lower: "",
    upper: "",
    effectiveFrom: "",
    effectiveTo: "",
    evidence: "",
  };
}

function formOf(record: TransferPricingRecord, contacts: ContactRecord[]): Form {
  const { policy } = record;
  return {
    policyId: record.policy_id,
    version: record.version,
    name: record.name,
    // An archived related party is not offered, so the form shows none chosen and Save waits for one.
    contactId: contacts.some((contact) => contact.contact_id === policy.contact_id) ? policy.contact_id : "",
    transaction: policy.transaction,
    method: policy.method,
    lower: policy.lower,
    upper: policy.upper,
    effectiveFrom: policy.effective_from,
    effectiveTo: policy.effective_to,
    evidence: policy.evidence,
  };
}

type TestForm = { from: string; to: string; costBase: string };

const BLANK_TEST: TestForm = { from: "", to: "", costBase: "" };

const onEnter = (act: () => void) => (event: KeyboardEvent) => {
  if (event.key === "Enter") {
    event.preventDefault();
    act();
  }
};

// The Transfer pricing screen: policies for sales to related parties, each
// with its method and arm's length range, and the tests recorded against
// them. A save adds a version; a test is a record. Nothing here posts,
// drafts or adjusts, and every figure, result and outcome is the kernel's text.
export function TransferPricingScreen({ active, titleId }: ScreenProps) {
  const [view, setView] = useState<TransferPricingView | undefined>(undefined);
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [form, setForm] = useState<Form>(freshForm);
  const [test, setTest] = useState<TestForm>(BLANK_TEST);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the view requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // The policy whose tests are on screen, read again when the screen is shown again.
  const shownPolicy = useRef<string | null>(null);

  const show = useCallback((next: TransferPricingView) => {
    shownPolicy.current = next.policy_id;
    setView(next);
  }, []);

  const load = useCallback(
    async (policyId: string | null) => {
      const turn = asked.current + 1;
      asked.current = turn;
      const reply = await send({ command: "transfer_pricing", args: { policy_id: policyId } }, "transfer_pricing");
      if (turn !== asked.current) {
        return;
      }
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      show(reply.value);
    },
    [show],
  );

  useEffect(() => {
    if (!active) {
      return;
    }
    void load(shownPolicy.current);
    void (async () => {
      const reply = await send({ command: "list_contacts", args: {} }, "contact_list");
      if (reply.ok) {
        setContacts(reply.value.filter((contact) => contact.state === "active"));
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    })();
  }, [active, load]);

  const guarded = async (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    // A write overtakes a view still being read, so the write's own view is the one shown.
    asked.current += 1;
    setBusy(true);
    try {
      await work();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const policies = view?.policies ?? [];
  const tests = view?.tests ?? [];
  const chosen = view === undefined || view.policy_id === null ? undefined : policies.find((record) => record.policy_id === view.policy_id);
  const latest = tests[0];
  const incomplete =
    form.name.trim() === "" ||
    form.contactId === "" ||
    form.lower.trim() === "" ||
    form.upper.trim() === "" ||
    form.effectiveFrom === "" ||
    form.effectiveTo === "" ||
    form.evidence.trim() === "";
  const testIncomplete = test.from === "" || test.to === "" || test.costBase.trim() === "";

  const edit = (changes: Partial<Form>) => setForm((current) => ({ ...current, ...changes }));

  const startNew = () => {
    setForm(freshForm());
    document.getElementById("transfer-pricing-name")?.focus();
  };

  const choose = (record: TransferPricingRecord) => {
    if (record.policy_id !== chosen?.policy_id) {
      setTest(BLANK_TEST);
    }
    setForm(formOf(record, contacts));
    setNotice({ kind: "done", text: `Loaded ${record.name} into the form with its tests.` });
    void load(record.policy_id);
  };

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (incomplete) {
      return;
    }
    const before = form;
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_transfer_pricing_policy",
          args: {
            policy_id: before.policyId,
            name: before.name,
            policy: {
              contact_id: before.contactId,
              transaction: before.transaction,
              method: before.method,
              lower: before.lower.trim(),
              upper: before.upper.trim(),
              effective_from: before.effectiveFrom,
              effective_to: before.effectiveTo,
              evidence: before.evidence,
            },
          },
        },
        "transfer_pricing",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      show(reply.value);
      const saved = reply.value.policies.find((record) => record.policy_id === reply.value.policy_id);
      if (saved === undefined) {
        return;
      }
      if (saved.policy_id !== before.policyId) {
        setTest(BLANK_TEST);
      }
      setForm(formOf(saved, contacts));
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      setNotice({
        kind: "done",
        text:
          before.policyId !== null && saved.version === before.version
            ? `Nothing changed; ${saved.name} stays at version ${saved.version}.`
            : `Saved ${saved.name}, version ${saved.version}. Nothing is posted.`,
      });
    });
  };

  const run = (event: FormEvent) => {
    event.preventDefault();
    if (chosen === undefined || testIncomplete) {
      return;
    }
    const { policy_id, name } = chosen;
    void guarded(async () => {
      const reply = await send(
        { command: "transfer_pricing_test", args: { policy_id, from: test.from, to: test.to, cost_base: test.costBase.trim() } },
        "transfer_pricing",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      show(reply.value);
      setTest(BLANK_TEST);
      const recorded = reply.value.tests[0];
      setNotice({
        kind: "done",
        text: `Recorded ${recorded === undefined ? "a test" : `test ${recorded.test_no}, ${OUTCOME_LABEL[recorded.outcome]},`} of ${name}. Nothing is posted.`,
      });
    });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Transfer pricing
        </h1>
      </header>
      <p className="summary">
        Policies for sales to related parties, tested against the arm's length range. Tests are for review only; nothing is posted.
      </p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label="Transfer pricing">
          <div className="stat">
            <dt>Policies</dt>
            <dd>{policies.length}</dd>
          </div>
          <div className="stat">
            <dt>Related party</dt>
            <dd className="stat-words">{chosen?.contact_name ?? "No policy chosen"}</dd>
          </div>
          <div className="stat">
            <dt>Tested measure</dt>
            <dd className="stat-words">
              {chosen === undefined ? "No policy chosen" : chosen.measure === null ? "Not tested" : MEASURE_LABEL[chosen.measure]}
            </dd>
          </div>
          <div className="stat">
            <dt>Tests recorded</dt>
            <dd>{tests.length}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Latest outcome</dt>
            <dd className="stat-words">{latest === undefined ? "No test yet" : OUTCOME_LABEL[latest.outcome]}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="transfer-pricing-policies-title">
          <div className="pane-body">
            <h2 id="transfer-pricing-policies-title">
              Policies <span className="count">{policies.length}</span>
            </h2>
            {view !== undefined && policies.length === 0 ? <p className="pane-empty">No policy yet. Write the first one in the form.</p> : null}
            <div className="actions">
              <button type="button" onClick={startNew}>
                New policy
              </button>
            </div>
          </div>
          {policies.length === 0 ? null : (
            <table aria-labelledby="transfer-pricing-policies-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Related party</th>
                  <th scope="col">Transaction</th>
                  <th scope="col">Method</th>
                  <th scope="col">Range</th>
                  <th scope="col">Effective</th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {policies.map((record) => (
                  <tr
                    key={record.policy_id}
                    tabIndex={0}
                    className={record === chosen ? "row-action row-current" : "row-action"}
                    aria-label={`Policy ${record.name}, ${record.contact_name}, ${METHOD_LABEL[record.policy.method]}, version ${record.version}. Press Enter to load it and its tests.`}
                    onClick={() => choose(record)}
                    onKeyDown={onEnter(() => choose(record))}
                  >
                    <th scope="row">{record.name}</th>
                    <td>{record.contact_name}</td>
                    <td>{TRANSACTION_LABEL[record.policy.transaction]}</td>
                    <td>{METHOD_LABEL[record.policy.method]}</td>
                    <td>
                      {record.policy.lower}% to {record.policy.upper}%
                    </td>
                    <td>
                      {record.policy.effective_from} to {record.policy.effective_to}
                    </td>
                    <td>
                      <span className="count">{record.version}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The policy in the form">
          <form className="pane-body" onSubmit={save} aria-labelledby="transfer-pricing-form-title">
            <h2 id="transfer-pricing-form-title">{form.policyId === null ? "New policy" : `${form.name}, version ${form.version}`}</h2>
            <div className="fields">
              <label className="wide">
                Name
                <input id="transfer-pricing-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
              </label>
              <label>
                Related party
                <select value={form.contactId} onChange={(event) => edit({ contactId: event.target.value })} required>
                  <option value="">Choose a contact</option>
                  {contacts.map((contact) => (
                    <option key={contact.contact_id} value={contact.contact_id}>
                      {contact.name}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Transaction
                <select value={form.transaction} onChange={(event) => edit({ transaction: event.target.value as TransferPricingTransaction })}>
                  {TRANSACTIONS.map((transaction) => (
                    <option key={transaction} value={transaction}>
                      {TRANSACTION_LABEL[transaction]}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Method
                <select
                  value={form.method}
                  onChange={(event) => edit({ method: event.target.value as TransferPricingMethod })}
                  aria-describedby="transfer-pricing-method-hint"
                >
                  {METHODS.map((method) => (
                    <option key={method} value={method}>
                      {METHOD_LABEL[method]}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Lower %
                <input
                  className="amount"
                  value={form.lower}
                  onChange={(event) => edit({ lower: event.target.value })}
                  autoComplete="off"
                  inputMode="decimal"
                  aria-describedby="transfer-pricing-method-hint"
                  required
                />
              </label>
              <label>
                Upper %
                <input
                  className="amount"
                  value={form.upper}
                  onChange={(event) => edit({ upper: event.target.value })}
                  autoComplete="off"
                  inputMode="decimal"
                  aria-describedby="transfer-pricing-method-hint"
                  required
                />
              </label>
              <label>
                Effective from
                <input type="date" value={form.effectiveFrom} onChange={(event) => edit({ effectiveFrom: event.target.value })} required />
              </label>
              <label>
                Effective to
                <input type="date" value={form.effectiveTo} onChange={(event) => edit({ effectiveTo: event.target.value })} required />
              </label>
              <label className="wide">
                Evidence
                <textarea value={form.evidence} onChange={(event) => edit({ evidence: event.target.value })} rows={3} required />
              </label>
            </div>
            <p id="transfer-pricing-method-hint" className="hint">
              Cost plus and transactional net margin are tested on the markup on cost, resale price on the gross margin. Comparable uncontrolled
              price and profit split are recorded without a test. Type the range ends as percentages with up to two decimals, such as 5.25.
            </p>
            {contacts.length === 0 ? <p className="hint">No active contact yet. Add the related party on the Contacts screen.</p> : null}
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
          </form>

          {chosen === undefined ? null : chosen.measure === null ? (
            <div className="pane-body">
              <h2 id="transfer-pricing-test-title">Test {chosen.name}</h2>
              <p className="pane-empty">This method is recorded without a test.</p>
            </div>
          ) : (
            <form className="pane-body" onSubmit={run} aria-labelledby="transfer-pricing-test-title">
              <h2 id="transfer-pricing-test-title">
                Test {chosen.name}: {MEASURE_LABEL[chosen.measure]}
              </h2>
              <div className="fields">
                <label>
                  From
                  <input
                    type="date"
                    value={test.from}
                    min={chosen.policy.effective_from}
                    max={chosen.policy.effective_to}
                    onChange={(event) => setTest({ ...test, from: event.target.value })}
                    required
                  />
                </label>
                <label>
                  To
                  <input
                    type="date"
                    value={test.to}
                    min={chosen.policy.effective_from}
                    max={chosen.policy.effective_to}
                    onChange={(event) => setTest({ ...test, to: event.target.value })}
                    required
                  />
                </label>
                <label>
                  Cost base ({view?.currency})
                  <input
                    className="amount"
                    value={test.costBase}
                    onChange={(event) => setTest({ ...test, costBase: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    aria-describedby="transfer-pricing-test-hint"
                    required
                  />
                </label>
              </div>
              <p id="transfer-pricing-test-hint" className="hint">
                Net sales are posted sales invoices less credit notes to this contact in the period, without tax.
              </p>
              <div className="actions">
                <button type="submit" className="primary" disabled={busy || testIncomplete}>
                  Run and record the test
                </button>
              </div>
            </form>
          )}

          <div className="pane-body">
            <h2 id="transfer-pricing-tests-title">
              Tests <span className="count">{tests.length}</span>
            </h2>
            {chosen === undefined ? <p className="pane-empty">Choose a policy to see its tests.</p> : null}
            {chosen !== undefined && tests.length === 0 ? <p className="pane-empty">No test recorded for this policy.</p> : null}
          </div>
          {tests.length === 0 ? null : (
            <table aria-labelledby="transfer-pricing-tests-title">
              <thead>
                <tr>
                  <th scope="col">Test</th>
                  <th scope="col">Period</th>
                  <th scope="col">Version</th>
                  <th scope="col" className="amount">
                    Net sales ({view?.currency})
                  </th>
                  <th scope="col" className="amount">
                    Cost base ({view?.currency})
                  </th>
                  <th scope="col" className="amount">
                    Measure
                  </th>
                  <th scope="col">Range</th>
                  <th scope="col">Outcome</th>
                  <th scope="col">By</th>
                  <th scope="col">Recorded</th>
                </tr>
              </thead>
              <tbody>
                {tests.map((item) => (
                  <tr key={item.test_no}>
                    <th scope="row">{item.test_no}</th>
                    <td>
                      {item.from} to {item.to}
                    </td>
                    <td>{item.policy_version}</td>
                    <td className="amount">{item.net_sales}</td>
                    <td className="amount">{item.cost_base}</td>
                    <td className="amount">{item.result === null ? "Not computable" : `${item.result}%`}</td>
                    <td>
                      {item.lower}% to {item.upper}%
                    </td>
                    <td>
                      <span className={OUTCOME_CLASS[item.outcome]}>{OUTCOME_LABEL[item.outcome]}</span>
                    </td>
                    <td>{item.tested_by}</td>
                    <td>{item.tested_at}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </aside>
      </div>
    </main>
  );
}
