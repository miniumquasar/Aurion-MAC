import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { AccountType } from "./generated/AccountType";
import type { AssetRegisterView } from "./generated/AssetRegisterView";
import type { AssetView } from "./generated/AssetView";
import type { DepreciationRunView } from "./generated/DepreciationRunView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// An asset as the person types it: every figure is text the kernel reads.
type Form = {
  assetId: string | null;
  version: number | undefined;
  name: string;
  acquired: string;
  cost: string;
  residual: string;
  lifeMonths: string;
  costAccountId: string;
  accumulatedAccountId: string;
  expenseAccountId: string;
  enabled: boolean;
};

function freshForm(): Form {
  return {
    assetId: null,
    version: undefined,
    name: "",
    acquired: today(),
    cost: "",
    residual: "",
    lifeMonths: "",
    costAccountId: "",
    accumulatedAccountId: "",
    expenseAccountId: "",
    enabled: true,
  };
}

function formOf(asset: AssetView): Form {
  return {
    assetId: asset.asset_id,
    version: asset.version,
    name: asset.name,
    acquired: asset.acquired,
    cost: asset.cost,
    residual: asset.residual,
    lifeMonths: asset.life_months,
    costAccountId: asset.cost_account_id,
    accumulatedAccountId: asset.accumulated_account_id,
    expenseAccountId: asset.expense_account_id,
    enabled: asset.enabled,
  };
}

// One of the three account choices: the active accounts of a type, and the
// account already chosen when it is no longer one of them.
export function AccountSelect({
  label,
  type,
  accounts,
  value,
  onChange,
}: {
  label: string;
  type: AccountType;
  accounts: AccountRecord[];
  value: string;
  onChange: (accountId: string) => void;
}) {
  const offered = accounts.filter((account) => account.active && account.type === type);
  const chosen = accounts.find((account) => account.account_id === value);
  return (
    <label>
      {label}
      <select value={value} onChange={(event) => onChange(event.target.value)} required>
        <option value="">Choose an account</option>
        {offered.map((account) => (
          <option key={account.account_id} value={account.account_id}>
            {account.code} {account.name}
          </option>
        ))}
        {chosen === undefined || offered.includes(chosen) ? null : (
          <option value={value}>
            {chosen.code} {chosen.name} (inactive)
          </option>
        )}
      </select>
    </label>
  );
}

// The Fixed assets screen: the register of assets, each with its straight-line
// schedule. A save adds a version. Preparing only makes ordinary journal
// drafts for the Journal entry screen; nothing here posts. Every amount and
// total is the kernel's text; the screen computes none of them, and every
// count is a list's length.
export function FixedAssetsScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty register is said only when it is one.
  const [register, setRegister] = useState<AssetRegisterView | undefined>(undefined);
  // The asset the schedule in the register belongs to.
  const [scheduleOf, setScheduleOf] = useState<string | null>(null);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [form, setForm] = useState<Form>(freshForm);
  const [asAt, setAsAt] = useState(today);
  const [run, setRun] = useState<DepreciationRunView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the register requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // Raised after a save and a real run, so that the register is read again.
  const [reads, setReads] = useState(0);

  const loadRegister = useCallback(async (assetId: string | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "list_assets", args: { schedule_of: assetId } }, "asset_register");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setRegister(reply.value);
    setScheduleOf(assetId);
    // Once a draft exists the kernel holds these four fixed: the form shows them as saved.
    const fixed = reply.value.assets.find((asset) => asset.asset_id === assetId && asset.locked);
    if (fixed !== undefined) {
      setForm((current) =>
        current.assetId === fixed.asset_id
          ? { ...current, acquired: fixed.acquired, cost: fixed.cost, residual: fixed.residual, lifeMonths: fixed.life_months }
          : current,
      );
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
      }
    })();
  }, [active]);

  // The register, with the schedule of the asset in the form, is read on
  // activation, on a choice of asset, and after a save and a real run.
  useEffect(() => {
    if (active) {
      void loadRegister(form.assetId);
    }
  }, [active, form.assetId, reads, loadRegister]);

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

  // A blank residual value means none, so it is not asked for.
  const incomplete = [
    form.name,
    form.acquired,
    form.cost,
    form.lifeMonths,
    form.costAccountId,
    form.accumulatedAccountId,
    form.expenseAccountId,
  ].some((text) => text.trim() === "");

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (incomplete) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_asset",
          args: {
            asset_id: form.assetId,
            name: form.name,
            acquired: form.acquired,
            cost: form.cost,
            residual: form.residual,
            life_months: form.lifeMonths,
            cost_account_id: form.costAccountId,
            accumulated_account_id: form.accumulatedAccountId,
            expense_account_id: form.expenseAccountId,
            enabled: form.enabled,
          },
        },
        "asset",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.assetId !== null && reply.value.version === form.version;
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
      const reply = await send({ command: "prepare_depreciation", args: { as_at: asAt, dry_run: dryRun } }, "depreciation_run");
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
          : `Prepared ${prepared} draft(s). Nothing is posted: they wait on the Journal entry screen for a person to post each one.`,
      });
      if (!reply.value.dry_run) {
        setReads((count) => count + 1);
      }
    });

  const startNew = () => {
    setForm(freshForm());
    document.getElementById("asset-name")?.focus();
  };

  const load = (asset: AssetView) => {
    setForm(formOf(asset));
    setNotice({ kind: "done", text: `Loaded ${asset.name} into the form.` });
    document.getElementById("asset-name")?.focus();
  };

  const assets = register?.assets ?? [];
  const locked = assets.some((asset) => asset.asset_id === form.assetId && asset.locked);
  // A schedule read for another asset is not this one's.
  const schedule = register !== undefined && scheduleOf === form.assetId ? register.schedule : [];

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Fixed assets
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
          Prepare the depreciation drafts
        </button>
      </header>
      <p className="summary">
        Nothing is posted here: a person posts each draft on the Journal entry screen. Depreciation prepared and net book
        value count prepared drafts, posted or not.
      </p>
      <Notices notice={notice} />

      {register === undefined ? null : (
        <dl className="stats" aria-label="The register in total">
          <div className="stat">
            <dt>Assets</dt>
            <dd>{assets.length}</dd>
          </div>
          <div className="stat">
            <dt>Cost</dt>
            <dd>{register.total_cost}</dd>
          </div>
          <div className="stat">
            <dt>Depreciation prepared</dt>
            <dd>{register.total_prepared}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Net book value</dt>
            <dd>{register.total_net_book_value}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="assets-title">
          <div className="pane-body">
            <h2 id="assets-title">
              Register <span className="count">{assets.length}</span>
            </h2>
            {register !== undefined && assets.length === 0 ? (
              <p className="pane-empty">No assets yet. Record the first one in the form.</p>
            ) : null}
            <div className="actions">
              <button type="button" onClick={startNew}>
                New asset
              </button>
            </div>
          </div>
          {assets.length === 0 ? null : (
            <table aria-labelledby="assets-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Acquired</th>
                  <th scope="col" className="amount">
                    Cost
                  </th>
                  <th scope="col" className="amount">
                    Prepared
                  </th>
                  <th scope="col" className="amount">
                    Net book value
                  </th>
                  <th scope="col">Switched</th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {assets.map((asset) => (
                  <tr
                    key={asset.asset_id}
                    tabIndex={0}
                    className={asset.asset_id === form.assetId ? "row-action row-current" : "row-action"}
                    aria-label={`Asset ${asset.name}: cost ${asset.cost}, net book value ${asset.net_book_value}. Press Enter to load it into the form and show its schedule.`}
                    onClick={() => load(asset)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        load(asset);
                      }
                    }}
                  >
                    <th scope="row">{asset.name}</th>
                    <td>{asset.acquired}</td>
                    <td className="amount">{asset.cost}</td>
                    <td className="amount">{asset.prepared}</td>
                    <td className="amount">{asset.net_book_value}</td>
                    <td>{asset.enabled ? "On" : "Off"}</td>
                    <td>
                      <span className="count">{asset.version}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {run === undefined ? null : (
            <>
              <div className="pane-body">
                <h2 id="assets-due-title">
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
                <table aria-labelledby="assets-due-title">
                  <thead>
                    <tr>
                      <th scope="col">Asset</th>
                      <th scope="col">Month end</th>
                      <th scope="col" className="amount">
                        Amount
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {run.due.map((due) => (
                      <tr key={`${due.asset_id}:${due.date}`}>
                        <th scope="row">{due.name}</th>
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

        <aside className="pane pane-detail" aria-label="The asset in the form">
          <form className="pane-body" onSubmit={save} aria-labelledby="asset-form-title">
            <h2 id="asset-form-title">{form.assetId === null ? "New asset" : `${form.name}, version ${form.version}`}</h2>
            <div className="fields">
              <label className="wide">
                Name
                <input id="asset-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
              </label>
              <label>
                Acquired on
                <input
                  value={form.acquired}
                  onChange={(event) => edit({ acquired: event.target.value })}
                  placeholder="YYYY-MM-DD"
                  autoComplete="off"
                  inputMode="numeric"
                  aria-describedby="asset-fixed-hint"
                  disabled={locked}
                  required
                />
              </label>
              <label>
                Cost
                <input
                  className="amount"
                  value={form.cost}
                  onChange={(event) => edit({ cost: event.target.value })}
                  autoComplete="off"
                  inputMode="decimal"
                  aria-describedby="asset-fixed-hint"
                  disabled={locked}
                  required
                />
              </label>
              <label>
                Residual value
                <input
                  className="amount"
                  value={form.residual}
                  onChange={(event) => edit({ residual: event.target.value })}
                  autoComplete="off"
                  inputMode="decimal"
                  aria-describedby="asset-fixed-hint"
                  disabled={locked}
                />
              </label>
              <label>
                Useful life in months
                <input
                  value={form.lifeMonths}
                  onChange={(event) => edit({ lifeMonths: event.target.value })}
                  autoComplete="off"
                  inputMode="numeric"
                  aria-describedby="asset-fixed-hint"
                  disabled={locked}
                  required
                />
              </label>
              <p id="asset-fixed-hint" className="hint">
                Fixed once a draft exists.
              </p>
              <AccountSelect
                label="Asset cost account"
                type="asset"
                accounts={accounts}
                value={form.costAccountId}
                onChange={(costAccountId) => edit({ costAccountId })}
              />
              <AccountSelect
                label="Accumulated depreciation account"
                type="asset"
                accounts={accounts}
                value={form.accumulatedAccountId}
                onChange={(accumulatedAccountId) => edit({ accumulatedAccountId })}
              />
              <AccountSelect
                label="Depreciation expense account"
                type="expense"
                accounts={accounts}
                value={form.expenseAccountId}
                onChange={(expenseAccountId) => edit({ expenseAccountId })}
              />
              <label className="inline">
                <input type="checkbox" checked={form.enabled} onChange={(event) => edit({ enabled: event.target.checked })} />
                Switched on
              </label>
              <p className="hint">Method: straight line.</p>
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
          </form>
          {schedule.length === 0 ? null : (
            <>
              <div className="pane-body">
                <h2 id="asset-schedule-title">
                  Depreciation schedule <span className="count">{schedule.length}</span>
                </h2>
              </div>
              <table aria-labelledby="asset-schedule-title">
                <thead>
                  <tr>
                    <th scope="col">Month end</th>
                    <th scope="col" className="amount">
                      Charge
                    </th>
                    <th scope="col">Draft</th>
                  </tr>
                </thead>
                <tbody>
                  {schedule.map((row) => (
                    <tr key={row.period_end}>
                      <td>{row.period_end}</td>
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
