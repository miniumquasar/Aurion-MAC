import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import { AccountSelect } from "./CreditRiskScreen";
import type { AccountRecord } from "./generated/AccountRecord";
import type { DividendRunView } from "./generated/DividendRunView";
import type { ShareholderReturnKind } from "./generated/ShareholderReturnKind";
import type { ShareholderReturnsView } from "./generated/ShareholderReturnsView";
import type { ShareholderReturnView } from "./generated/ShareholderReturnView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const KINDS: ShareholderReturnKind[] = ["dividend", "buy_back"];

const KIND_LABEL: Record<ShareholderReturnKind, string> = { dividend: "Dividend", buy_back: "Buy-back" };

type Form = {
  proposalId: string | null;
  version: number | undefined;
  kind: ShareholderReturnKind;
  date: string;
  amount: string;
  perShare: string;
  shares: string;
  reason: string;
};

function freshForm(): Form {
  return { proposalId: null, version: undefined, kind: "dividend", date: today(), amount: "", perShare: "", shares: "", reason: "" };
}

function formOf(item: ShareholderReturnView): Form {
  return {
    proposalId: item.proposal_id,
    version: item.version,
    kind: item.kind,
    date: item.date,
    // A proposal given per share leaves the total to the kernel.
    amount: item.per_share === "" ? item.amount : "",
    perShare: item.per_share,
    shares: item.shares,
    reason: item.reason,
  };
}

function runWords(run: DividendRunView): string {
  if (run.already_prepared) {
    return "Already prepared.";
  }
  return run.dry_run ? `Dry run: ${run.proposal.verdict}.` : "Draft prepared.";
}

const blank = (text: string) => text.trim() === "";

function CheckStatus({ item }: { item: ShareholderReturnView }) {
  return <span className={item.within ? "status status-pass" : "status status-fail"}>{item.verdict}</span>;
}

// The Shareholder returns screen: dividend and buy-back proposals, each
// checked against the distributable reserves at its date less the earlier
// dividend drafts not yet posted. Preparing only makes one ordinary journal
// draft for a dividend; a person posts it on the Journal entry screen.
// Every reserve, total and check is the kernel's text; the screen computes
// none of them, and every count is a list's length.
export function ShareholderReturnsScreen({ active, titleId }: ScreenProps) {
  const [asAt, setAsAt] = useState(today);
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [view, setView] = useState<ShareholderReturnsView | undefined>(undefined);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [form, setForm] = useState<Form>(freshForm);
  // The map as the person ticks it; undefined while it is the saved one.
  const [typedMap, setTypedMap] = useState<string[] | undefined>(undefined);
  const [debitId, setDebitId] = useState("");
  const [payableId, setPayableId] = useState("");
  const [run, setRun] = useState<DividendRunView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  // Unsaved edits are not the kernel's: a run would use the saved version.
  const [dirty, setDirty] = useState(false);
  const inFlight = useRef(false);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // Raised after a save and a real run, so that the proposals are read again.
  const [reads, setReads] = useState(0);

  const loadView = useCallback(async (at: string) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "shareholder_returns", args: { as_at: at } }, "shareholder_returns");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      // The figures of another date are not left showing.
      setView(undefined);
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setView(reply.value);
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

  // Read on activation and on each whole date; a date still being typed is not asked for.
  const whole = asAt.trim().length === "YYYY-MM-DD".length;
  useEffect(() => {
    if (active && whole) {
      void loadView(asAt.trim());
    }
  }, [active, whole, asAt, reads, loadView]);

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

  const incomplete =
    blank(form.date) || blank(form.reason) || (blank(form.amount) && (blank(form.perShare) || blank(form.shares)));

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (incomplete) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_shareholder_return",
          args: {
            proposal_id: form.proposalId,
            kind: form.kind,
            date: form.date,
            amount: form.amount,
            per_share: form.perShare,
            shares: form.shares,
            reason: form.reason,
          },
        },
        "shareholder_return",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.proposalId !== null && reply.value.version === form.version;
      setForm(formOf(reply.value));
      setDirty(false);
      if (unchanged) {
        setNotice({ kind: "done", text: `Nothing changed; proposal ${reply.value.proposal_id} stays at version ${reply.value.version}.` });
      } else {
        // What an earlier run found belongs to the earlier version.
        setRun(undefined);
        setNotice({
          kind: "done",
          text: `Saved proposal ${reply.value.proposal_id}, version ${reply.value.version}: ${reply.value.amount}, ${reply.value.verdict}. Nothing is posted.`,
        });
      }
      setReads((count) => count + 1);
    });
  };

  const prepare = (dryRun: boolean) => {
    const { proposalId, version } = form;
    if (proposalId === null || version === undefined) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "prepare_dividend",
          args: { proposal_id: proposalId, version, debit_account_id: debitChoice, payable_account_id: payableId, dry_run: dryRun },
        },
        "dividend_run",
      );
      if (!reply.ok) {
        setRun(undefined);
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      const { proposal } = reply.value;
      setRun(reply.value);
      setNotice({
        kind: "done",
        text: `Version ${proposal.version} on ${proposal.date}: available ${proposal.available}, this proposal ${proposal.amount}, ${proposal.verdict}. Nothing is posted.`,
      });
      if (!reply.value.dry_run) {
        setReads((count) => count + 1);
      }
    });
  };

  const saveMap = (event: FormEvent) => {
    event.preventDefault();
    if (view === undefined) {
      return;
    }
    const before = view.map?.version;
    void guarded(async () => {
      const reply = await send({ command: "save_distributable_map", args: { accounts: mapForm } }, "distributable_map_saved");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the current version writes nothing: the kernel answers with that version.
      const { version } = reply.value;
      setNotice({
        kind: "done",
        text:
          version === before
            ? `Nothing changed; the distributable accounts stay at version ${version}.`
            : `Saved the distributable accounts, version ${version}. Nothing is posted.`,
      });
      setView((current) => (current === undefined ? current : { ...current, map: reply.value }));
      setTypedMap(undefined);
      setReads((count) => count + 1);
    });
  };

  const startNew = () => {
    setForm(freshForm());
    setDirty(false);
    setRun(undefined);
    document.getElementById("shareholder-return-kind")?.focus();
  };

  const load = (item: ShareholderReturnView) => {
    setForm(formOf(item));
    setDirty(false);
    // What a run found belongs to the proposal it ran for.
    setRun(undefined);
    setNotice({ kind: "done", text: `Loaded proposal ${item.proposal_id} into the form.` });
    document.getElementById("shareholder-return-kind")?.focus();
  };

  const proposals = view?.proposals ?? [];
  const chosen = proposals.find((item) => item.proposal_id === form.proposalId);
  // A proposal with a draft is fixed: the kernel refuses a second version of it.
  const drafted = chosen !== undefined && chosen.draft_id !== null;
  const mapped = view?.map?.accounts ?? [];
  const mapForm = typedMap ?? mapped;
  const toggle = (accountId: string, on: boolean) =>
    setTypedMap(on ? [...mapForm, accountId] : mapForm.filter((id) => id !== accountId));
  // A mapped account that has since become restricted stays shown, so it can be cleared.
  const mapChoices = accounts.filter(
    (account) =>
      (account.type === "equity" && !account.flags.includes("restricted_equity")) || mapForm.includes(account.account_id),
  );
  const inUse = accounts.filter((account) => account.active);
  // The kernel debits an active mapped Equity account that is not restricted, and credits an active Liability
  // account without a flag.
  const debitAccounts = inUse.filter(
    (account) =>
      account.type === "equity" && mapped.includes(account.account_id) && !account.flags.includes("restricted_equity"),
  );
  const payableAccounts = inUse.filter((account) => account.type === "liability" && account.flags.length === 0);
  // A debit account no longer offered (dropped from the saved map, or since restricted) is not chosen.
  const debitChoice = debitAccounts.some((account) => account.account_id === debitId) ? debitId : "";
  const notReady =
    busy ||
    dirty ||
    form.proposalId === null ||
    form.version === undefined ||
    form.kind === "buy_back" ||
    debitChoice === "" ||
    payableId === "";

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Shareholder returns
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
        <AccountSelect
          label="Debit account"
          accounts={debitAccounts}
          value={debitChoice}
          disabled={busy}
          onChange={(accountId) => {
            setDebitId(accountId);
            setRun(undefined);
          }}
        />
        <AccountSelect
          label="Dividends payable account"
          accounts={payableAccounts}
          value={payableId}
          disabled={busy}
          onChange={(accountId) => {
            setPayableId(accountId);
            setRun(undefined);
          }}
        />
        <button type="button" onClick={() => prepare(true)} disabled={notReady}>
          Dry run
        </button>
        <button type="button" className="primary" onClick={() => prepare(false)} disabled={notReady}>
          Prepare the dividend draft
        </button>
      </header>
      <p className="summary">
        Preparing makes one journal draft for a dividend; a person posts it on the Journal entry screen. A buy-back is
        checked, but this version makes no draft for it.
      </p>
      <Notices notice={notice} />
      {run === undefined ? null : <p className="summary">{runWords(run)}</p>}

      {view === undefined ? null : (
        <dl className="stats" aria-label={`The reserves as at ${view.as_at}`}>
          <div className="stat">
            <dt>Distributable reserves</dt>
            <dd>{view.reserves}</dd>
          </div>
          <div className="stat">
            <dt>Proposed</dt>
            <dd>{view.proposed}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Headroom</dt>
            <dd>{view.headroom}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="shareholder-returns-list-title">
          <div className="pane-body">
            <h2 id="shareholder-returns-list-title">
              Proposals <span className="count">{proposals.length}</span>
            </h2>
            {view !== undefined && proposals.length === 0 ? (
              <p className="pane-empty">No proposals yet. Record the first one in the form.</p>
            ) : null}
            <div className="actions">
              <button type="button" onClick={startNew}>
                New proposal
              </button>
            </div>
          </div>
          {proposals.length === 0 ? null : (
            <table aria-labelledby="shareholder-returns-list-title">
              <thead>
                <tr>
                  <th scope="col">Date</th>
                  <th scope="col">Kind</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col" className="amount">
                    Available
                  </th>
                  <th scope="col">Check</th>
                  <th scope="col">Draft</th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {proposals.map((item) => (
                  <tr
                    key={item.proposal_id}
                    tabIndex={0}
                    className={item.proposal_id === form.proposalId ? "row-action row-current" : "row-action"}
                    aria-label={`${KIND_LABEL[item.kind]} on ${item.date}, ${item.amount}: ${item.verdict}. Press Enter to load it into the form.`}
                    onClick={() => load(item)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        load(item);
                      }
                    }}
                  >
                    <th scope="row">{item.date}</th>
                    <td>{KIND_LABEL[item.kind]}</td>
                    <td className="amount">{item.amount}</td>
                    <td className="amount">{item.available}</td>
                    <td>
                      <CheckStatus item={item} />
                    </td>
                    <td>
                      {item.draft_id !== null ? (
                        <span className="status status-pass">Draft prepared</span>
                      ) : item.kind === "buy_back" ? (
                        <span className="chip chip-outline">Checked only</span>
                      ) : (
                        <span className="status status-pending">Not yet</span>
                      )}
                    </td>
                    <td>
                      <span className="count">{item.version}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <form className="pane-foot" onSubmit={saveMap} aria-labelledby="distributable-map-title">
            <h2 id="distributable-map-title">
              Distributable accounts<span className="visually-hidden">, version</span>{" "}
              <span className="count">{view?.map?.version ?? 0}</span>
            </h2>
            <fieldset className="checks" disabled={busy || view === undefined}>
              <legend>Equity accounts whose balances can be distributed</legend>
              {mapChoices.length === 0 ? <p className="hint">No equity account without restricted equity yet.</p> : null}
              {mapChoices.map((account) => (
                <label key={account.account_id}>
                  <input
                    type="checkbox"
                    checked={mapForm.includes(account.account_id)}
                    onChange={(event) => toggle(account.account_id, event.target.checked)}
                  />
                  {account.code} {account.name}
                </label>
              ))}
            </fieldset>
            {view === undefined ? null : (
              <p className="hint">
                Mapped {view.mapped} plus current earnings {view.current_earnings}.
              </p>
            )}
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || view === undefined}>
                Save as a new version
              </button>
            </div>
          </form>
        </section>

        <aside className="pane pane-detail" aria-label="The proposal in the form">
          <form onSubmit={save} aria-labelledby="shareholder-return-form-title">
            <div className="pane-body">
              <h2 id="shareholder-return-form-title">
                {form.proposalId === null ? "New proposal" : `Proposal ${form.proposalId}, version ${form.version}`}
              </h2>
              <div className="fields">
                <label>
                  Kind
                  <select
                    id="shareholder-return-kind"
                    value={form.kind}
                    onChange={(event) => edit({ kind: event.target.value as ShareholderReturnKind })}
                    disabled={drafted}
                  >
                    {KINDS.map((kind) => (
                      <option key={kind} value={kind}>
                        {KIND_LABEL[kind]}
                      </option>
                    ))}
                  </select>
                </label>
                <label>
                  Date
                  <input
                    value={form.date}
                    onChange={(event) => edit({ date: event.target.value })}
                    placeholder="YYYY-MM-DD"
                    autoComplete="off"
                    inputMode="numeric"
                    disabled={drafted}
                    required
                  />
                </label>
                <label>
                  Total amount
                  <input
                    className="amount"
                    value={form.amount}
                    onChange={(event) => edit({ amount: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    disabled={drafted}
                  />
                </label>
                <label>
                  Amount per share
                  <input
                    className="amount"
                    value={form.perShare}
                    onChange={(event) => edit({ perShare: event.target.value })}
                    autoComplete="off"
                    inputMode="decimal"
                    disabled={drafted}
                  />
                </label>
                <label>
                  Shares
                  <input
                    className="amount"
                    value={form.shares}
                    onChange={(event) => edit({ shares: event.target.value })}
                    autoComplete="off"
                    inputMode="numeric"
                    disabled={drafted}
                  />
                </label>
                <label className="wide">
                  Reason
                  <input
                    value={form.reason}
                    onChange={(event) => edit({ reason: event.target.value })}
                    autoComplete="off"
                    disabled={drafted}
                    required
                  />
                </label>
                <p className="hint">
                  {drafted ? "Fixed once its draft exists." : "Type the total, or the amount per share and the shares."}
                </p>
              </div>
            </div>
            <div className="pane-foot">
              <div className="actions">
                <button type="submit" className="primary" disabled={busy || incomplete || drafted}>
                  Save as a new version
                </button>
              </div>
            </div>
          </form>
          {chosen === undefined ? null : (
            <>
              <div className="pane-body">
                <h2 id="shareholder-return-check-title">Check at {chosen.date}</h2>
              </div>
              <table aria-labelledby="shareholder-return-check-title">
                <tbody>
                  <tr>
                    <th scope="row">Reserves at {chosen.date}</th>
                    <td className="amount">{chosen.reserves}</td>
                  </tr>
                  <tr>
                    <th scope="row">Earlier drafts</th>
                    <td className="amount">{chosen.earlier}</td>
                  </tr>
                  <tr>
                    <th scope="row">Available</th>
                    <td className="amount">{chosen.available}</td>
                  </tr>
                  <tr>
                    <th scope="row">This proposal</th>
                    <td className="amount">{chosen.amount}</td>
                  </tr>
                  <tr>
                    <th scope="row">Check</th>
                    <td>
                      <CheckStatus item={chosen} />
                    </td>
                  </tr>
                </tbody>
              </table>
            </>
          )}
        </aside>
      </div>
    </main>
  );
}
