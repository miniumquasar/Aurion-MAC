import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { AccountType } from "./generated/AccountType";
import type { EarningsMapRecord } from "./generated/EarningsMapRecord";
import type { EarningsQualityView } from "./generated/EarningsQualityView";
import type { FiscalYearRecord } from "./generated/FiscalYearRecord";
import type { QualityScore } from "./generated/QualityScore";
import type { QualityVerdict } from "./generated/QualityVerdict";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const VERDICTS: Record<QualityVerdict, { label: string; className: string }> = {
  safe: { label: "Safe", className: "status status-pass" },
  not_flagged: { label: "Not flagged", className: "status status-pass" },
  grey: { label: "Grey", className: "status status-pending" },
  distress: { label: "Distress", className: "status status-fail" },
  flagged: { label: "Flagged", className: "status status-fail" },
};

// The account ids of each mapped input, as the person ticks them.
type MapForm = { depreciation: string[]; ppe: string[]; selling_admin: string[] };

const EMPTY: MapForm = { depreciation: [], ppe: [], selling_admin: [] };

const GROUPS: { input: keyof MapForm; legend: string; type: AccountType; none: string }[] = [
  { input: "depreciation", legend: "Depreciation", type: "expense", none: "No expense account yet." },
  { input: "ppe", legend: "Property, plant and equipment", type: "asset", none: "No asset account yet." },
  { input: "selling_admin", legend: "Selling and administrative expenses", type: "expense", none: "No expense account yet." },
];

function mapOf(record: EarningsMapRecord): MapForm {
  return { depreciation: record.depreciation, ppe: record.ppe, selling_admin: record.selling_admin };
}

function verdictText(verdict: QualityVerdict | null): string {
  return verdict === null ? "n/a" : VERDICTS[verdict].label;
}

// One score: a row per variable with its inputs, then the score on the total line.
function ScoreTable({ id, title, score }: { id: string; title: string; score: QualityScore }) {
  const verdict = score.verdict === null ? undefined : VERDICTS[score.verdict];
  return (
    <>
      <div className="pane-body">
        <h2 id={id}>{title}</h2>
      </div>
      <table aria-labelledby={id}>
        <thead>
          <tr>
            <th scope="col">Variable</th>
            <th scope="col" className="amount">
              Weight
            </th>
            <th scope="col">Formula</th>
            <th scope="col">Inputs</th>
            <th scope="col" className="amount">
              Value
            </th>
          </tr>
        </thead>
        <tbody>
          {score.variables.map((variable) => (
            <tr key={variable.id}>
              <th scope="row">{variable.name}</th>
              <td className="amount">{variable.coefficient}</td>
              <td>{variable.formula}</td>
              <td>
                {variable.inputs.length === 0 ? null : (
                  <ul>
                    {variable.inputs.map((input) => (
                      <li key={input.label}>
                        {input.label}: {input.amount}
                      </li>
                    ))}
                  </ul>
                )}
                {variable.missing === null ? null : <p className="hint">{variable.missing}</p>}
              </td>
              <td className="amount">{variable.value}</td>
            </tr>
          ))}
          <tr className="total-line">
            <th scope="row">Score</th>
            <td colSpan={3}>
              {score.basis}
              {score.reason === null ? null : <p className="hint">{score.reason}</p>}
            </td>
            <td className="amount">
              {score.value}
              {verdict === undefined ? null : (
                <>
                  {" "}
                  <span className={verdict.className}>{verdict.label}</span>
                </>
              )}
            </td>
          </tr>
        </tbody>
      </table>
    </>
  );
}

// The Earnings quality screen: the Altman Z'' and Beneish M-scores of a fiscal
// year, each variable with the figures it read. The account mapping a person
// saves adds a version; nothing here posts or drafts. Every amount, ratio and
// score is the kernel's text; the screen computes none of them.
export function EarningsQualityScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [years, setYears] = useState<FiscalYearRecord[] | undefined>(undefined);
  const [yearId, setYearId] = useState("");
  const [accounts, setAccounts] = useState<AccountRecord[] | undefined>(undefined);
  const [view, setView] = useState<EarningsQualityView | undefined>(undefined);
  // The saved version of the mapping, from the last answer or save.
  const [record, setRecord] = useState<EarningsMapRecord | undefined>(undefined);
  // False until a reply has said which version is saved: until then the form cannot be saved over it.
  const [mapKnown, setMapKnown] = useState(false);
  // The mapping as ticked; undefined while it is the saved version's.
  const [typed, setTyped] = useState<MapForm | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const load = useCallback(async (fiscalYearId: string) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "earnings_quality", args: { fiscal_year_id: fiscalYearId } }, "earnings_quality");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setView(undefined);
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setView(reply.value);
    setRecord(reply.value.map ?? undefined);
    setMapKnown(true);
  }, []);

  useEffect(() => {
    if (!active) {
      return;
    }
    void (async () => {
      const list = await send({ command: "list_fiscal_years", args: {} }, "fiscal_year_list");
      if (!list.ok) {
        setNotice({ kind: "refused", code: list.code, detail: list.detail });
        return;
      }
      setYears(list.value.years);
      // The years come oldest first; the latest is the one chosen first.
      setYearId((current) => (current === "" ? (list.value.years.at(-1)?.fiscal_year_id ?? "") : current));
    })();
    void (async () => {
      const reply = await send({ command: "list_accounts", args: {} }, "account_list");
      if (reply.ok) {
        setAccounts(reply.value);
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    })();
  }, [active]);

  useEffect(() => {
    if (active && yearId !== "") {
      void load(yearId);
    }
  }, [active, yearId, load]);

  const form = typed ?? (record === undefined ? EMPTY : mapOf(record));
  const toggle = (input: keyof MapForm, accountId: string, on: boolean) =>
    setTyped({ ...form, [input]: on ? [...form[input], accountId] : form[input].filter((id) => id !== accountId) });

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send({ command: "save_earnings_map", args: form }, "earnings_map_saved");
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
            ? `Nothing changed; the account mapping stays at version ${version}.`
            : `Saved the account mapping, version ${version}. Nothing is posted.`,
      });
      setRecord(reply.value);
      setMapKnown(true);
      setTyped(undefined);
      if (yearId !== "") {
        await load(yearId);
      }
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const period = view === undefined ? "" : `, ${view.from} to ${view.to}`;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Earnings quality
        </h1>
        {years === undefined || years.length === 0 ? null : (
          <label className="page-head-field">
            Fiscal year
            <select
              value={yearId}
              disabled={busy}
              onChange={(event) => {
                setYearId(event.target.value);
                // The scores shown and a refusal belong to the year they were asked for.
                setView(undefined);
                setNotice(NO_NOTICE);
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
      </header>
      <p className="summary">Nothing is posted.</p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label={`The scores of ${view.from} to ${view.to}`}>
          <div className="stat stat-key">
            <dt>Z''</dt>
            <dd>{view.altman.value}</dd>
          </div>
          <div className="stat">
            <dt>Zone</dt>
            <dd className="stat-words">{verdictText(view.altman.verdict)}</dd>
          </div>
          <div className="stat stat-key">
            <dt>M-score</dt>
            <dd>{view.beneish.value}</dd>
          </div>
          <div className="stat">
            <dt>Flag</dt>
            <dd className="stat-words">{verdictText(view.beneish.verdict)}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-label="The scores">
          {years !== undefined && years.length === 0 ? <p className="pane-empty">No fiscal year yet.</p> : null}
          {view === undefined ? null : (
            <>
              <ScoreTable id="earnings-altman-title" title={`Altman Z''${period}`} score={view.altman} />
              <ScoreTable
                id="earnings-beneish-title"
                title={`Beneish M-score${period} against ${view.prior ?? "no prior year"}`}
                score={view.beneish}
              />
            </>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The account mapping in the form">
          <form className="pane-body" onSubmit={(event) => void save(event)} aria-labelledby="earnings-map-title">
            <h2 id="earnings-map-title">
              Account mapping<span className="visually-hidden">, version</span>{" "}
              <span className="count">{record?.version ?? 0}</span>
            </h2>
            {GROUPS.map((group) => {
              // A chosen account retyped since the save is shown too, so it can be cleared.
              const choices = (accounts ?? []).filter(
                (account) => account.type === group.type || form[group.input].includes(account.account_id),
              );
              return (
                <fieldset key={group.input} className="checks" disabled={busy || !mapKnown}>
                  <legend>{group.legend}</legend>
                  {accounts !== undefined && choices.length === 0 ? <p className="hint">{group.none}</p> : null}
                  {choices.map((account) => (
                    <label key={account.account_id}>
                      <input
                        type="checkbox"
                        checked={form[group.input].includes(account.account_id)}
                        onChange={(event) => toggle(group.input, account.account_id, event.target.checked)}
                      />
                      {account.code} {account.name}
                    </label>
                  ))}
                </fieldset>
              );
            })}
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || !mapKnown}>
                Save as a new version
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
