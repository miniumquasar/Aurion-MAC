import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { CommandArgs } from "./generated/CommandArgs";
import type { ConsolidationDefinition } from "./generated/ConsolidationDefinition";
import type { ConsolidationRecord } from "./generated/ConsolidationRecord";
import type { ConsolidationView } from "./generated/ConsolidationView";
import type { Worksheet } from "./generated/Worksheet";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// A member's return and its two rates, as typed.
type MemberRow = { key: string; sha256: string; closing: string; average: string };
// A member's account placed on a code of this book's chart.
type MappingRow = { key: string; member: string; memberCode: string; groupCode: string };
// An intercompany balance and its counterpart, members by their return's seal.
type PairRow = { key: string; member: string; account: string; counterpart: string; counterpartAccount: string };

type Form = { id: string | undefined; name: string; periodEnd: string; members: MemberRow[]; mappings: MappingRow[]; pairs: PairRow[] };

const blankMember = (): MemberRow => ({ key: crypto.randomUUID(), sha256: "", closing: "", average: "" });
const blankMapping = (): MappingRow => ({ key: crypto.randomUUID(), member: "", memberCode: "", groupCode: "" });
const blankPair = (): PairRow => ({ key: crypto.randomUUID(), member: "", account: "", counterpart: "", counterpartAccount: "" });
const blankForm = (): Form => ({ id: undefined, name: "", periodEnd: "", members: [blankMember()], mappings: [], pairs: [] });

function formOf(record: ConsolidationRecord): Form {
  const { members, eliminations, period_end } = record.definition;
  return {
    id: record.consolidation_id,
    name: record.name,
    periodEnd: period_end,
    members: members.map((member) => ({ key: crypto.randomUUID(), sha256: member.return_sha256, closing: member.closing_rate, average: member.average_rate })),
    mappings: members.flatMap((member) =>
      member.mappings.map((mapping) => ({ key: crypto.randomUUID(), member: member.return_sha256, memberCode: mapping.member_code, groupCode: mapping.group_code })),
    ),
    pairs: eliminations.map((pair) => ({
      key: crypto.randomUUID(),
      member: pair.member,
      account: pair.account,
      counterpart: pair.counterpart,
      counterpartAccount: pair.counterpart_account,
    })),
  };
}

const onEnter = (act: () => void) => (event: KeyboardEvent) => {
  if (event.key === "Enter") {
    event.preventDefault();
    act();
  }
};

// The Consolidation screen: each book exports a sealed return of its balances;
// the parent imports them and saves a consolidation (members, rates, mappings,
// intercompany pairs) whose worksheet the kernel works out. Nothing is posted;
// every figure is the kernel's text and every count is a list's length.
export function ConsolidationScreen({ active, titleId }: ScreenProps) {
  const [view, setView] = useState<ConsolidationView | undefined>(undefined);
  const [sheet, setSheet] = useState<Worksheet | null>(null);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [form, setForm] = useState<Form>(blankForm);
  const [importPath, setImportPath] = useState("");
  const [exportEnd, setExportEnd] = useState("");
  const [exportTo, setExportTo] = useState("");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // The consolidation whose worksheet is asked for.
  const chosen = useRef<string | undefined>(undefined);
  // Count the view and the list requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  const listed = useRef(0);

  const refuse = (reply: { code: string; detail?: string }) => setNotice({ kind: "refused", code: reply.code, detail: reply.detail });

  const load = useCallback(async () => {
    const turn = asked.current + 1;
    asked.current = turn;
    const listTurn = listed.current + 1;
    listed.current = listTurn;
    const id = chosen.current;
    const [reply, accountReply] = await Promise.all([
      send({ command: "consolidation", args: { consolidation_id: id } }, "consolidation"),
      send({ command: "list_accounts", args: {} }, "account_list"),
    ]);
    if (listTurn === listed.current) {
      if (accountReply.ok) {
        setAccounts(accountReply.value);
      } else {
        setNotice({ kind: "refused", code: accountReply.code, detail: accountReply.detail });
      }
    }
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setView(reply.value);
    if (reply.value.worksheet !== null) {
      setSheet(reply.value.worksheet);
    }
  }, []);

  useEffect(() => {
    if (active) {
      void load();
    }
  }, [active, load]);

  // One call at a time: the ref, not the state, is the guard.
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

  // A command that answers with the view: it overtakes one still being read. Import and
  // export answer without a worksheet, so the one shown stays (its inputs cannot change).
  const write = (request: CommandArgs, done: (next: ConsolidationView) => string) =>
    guarded(async () => {
      asked.current += 1;
      const reply = await send(request, "consolidation");
      if (!reply.ok) {
        refuse(reply);
        return;
      }
      setView(reply.value);
      if (reply.value.worksheet !== null) {
        setSheet(reply.value.worksheet);
      }
      setNotice({ kind: "done", text: done(reply.value) });
    });

  const currency = view?.currency ?? "";
  const returns = view?.returns ?? [];
  const consolidations = view?.consolidations ?? [];
  const returnOf = (sha256: string) => returns.find((record) => record.sha256 === sha256);
  const entityOf = (sha256: string) => returnOf(sha256)?.entity_return.entity ?? sha256;
  const accountsOf = (sha256: string) => returnOf(sha256)?.entity_return.accounts ?? [];
  const chosenMembers = form.members.filter((member) => member.sha256 !== "");

  const incomplete =
    form.name.trim() === "" ||
    form.periodEnd === "" ||
    form.members.length === 0 ||
    form.members.some((member) => member.sha256 === "" || member.closing.trim() === "" || member.average.trim() === "") ||
    form.mappings.some((mapping) => mapping.member === "" || mapping.memberCode === "" || mapping.groupCode === "") ||
    form.pairs.some((pair) => pair.member === "" || pair.account === "" || pair.counterpart === "" || pair.counterpartAccount === "");

  const choose = (record: ConsolidationRecord) => {
    chosen.current = record.consolidation_id;
    setForm(formOf(record));
    void load();
  };

  const editMember = (key: string, changes: Partial<MemberRow>) =>
    setForm((current) => ({ ...current, members: current.members.map((row) => (row.key === key ? { ...row, ...changes } : row)) }));
  const editMapping = (key: string, changes: Partial<MappingRow>) =>
    setForm((current) => ({ ...current, mappings: current.mappings.map((row) => (row.key === key ? { ...row, ...changes } : row)) }));
  const editPair = (key: string, changes: Partial<PairRow>) =>
    setForm((current) => ({ ...current, pairs: current.pairs.map((row) => (row.key === key ? { ...row, ...changes } : row)) }));

  // A member taken out, or given another return, takes its mappings and pairs with it.
  const without = (current: Form, gone: string): Form =>
    gone === ""
      ? current
      : {
          ...current,
          mappings: current.mappings.filter((row) => row.member !== gone),
          pairs: current.pairs.filter((row) => row.member !== gone && row.counterpart !== gone),
        };

  // A return in the book's currency translates at 1, so both rates are filled in; any other
  // return starts with none, so the rates of the one before are not kept.
  const chooseReturn = (member: MemberRow, sha256: string) => {
    const own = returnOf(sha256)?.entity_return.currency === currency;
    const changes = own ? { sha256, closing: "1", average: "1" } : { sha256, closing: "", average: "" };
    setForm((current) => ({ ...without(current, member.sha256), members: current.members.map((row) => (row.key === member.key ? { ...row, ...changes } : row)) }));
  };

  const removeMember = (removed: MemberRow) =>
    setForm((current) => ({ ...without(current, removed.sha256), members: current.members.filter((row) => row.key !== removed.key) }));

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (incomplete) {
      return;
    }
    const name = form.name.trim();
    const definition: ConsolidationDefinition = {
      period_end: form.periodEnd,
      members: form.members.map((member) => ({
        return_sha256: member.sha256,
        closing_rate: member.closing.trim(),
        average_rate: member.average.trim(),
        mappings: form.mappings
          .filter((mapping) => mapping.member === member.sha256)
          .map((mapping) => ({ member_code: mapping.memberCode, group_code: mapping.groupCode })),
      })),
      eliminations: form.pairs.map((pair) => ({
        member: pair.member,
        account: pair.account,
        counterpart: pair.counterpart,
        counterpart_account: pair.counterpartAccount,
      })),
    };
    // A save equal to the latest version writes nothing: the kernel answers with that version.
    const prior = form.id === undefined ? undefined : consolidations.find((item) => item.consolidation_id === form.id)?.version;
    void write({ command: "save_consolidation", args: { consolidation_id: form.id, name, definition } }, (next) => {
      const saved = next.worksheet;
      if (saved === null) {
        return `Saved ${name}. Nothing is posted.`;
      }
      chosen.current = saved.consolidation_id;
      const record = next.consolidations.find((item) => item.consolidation_id === saved.consolidation_id);
      if (record !== undefined) {
        setForm(formOf(record));
      }
      if (form.id !== undefined && saved.version === prior) {
        return `Nothing changed; ${saved.name} stays at version ${saved.version}.`;
      }
      return `Saved ${name}, version ${saved.version}. Its worksheet is beside the form. Nothing is posted.`;
    });
  };

  const importOne = (event: FormEvent) => {
    event.preventDefault();
    const path = importPath.trim();
    if (path === "") {
      return;
    }
    const before = returns.length;
    void write({ command: "import_entity_return", args: { path } }, (next) => {
      setImportPath("");
      return next.returns.length === before ? `The return in ${path} was imported already; nothing was written.` : `Imported the return in ${path}.`;
    });
  };

  const exportOne = (event: FormEvent) => {
    event.preventDefault();
    const to = exportTo.trim();
    if (exportEnd === "" || to === "") {
      return;
    }
    const end = exportEnd;
    void write({ command: "export_entity_return", args: { period_end: end, save_to: to } }, () => {
      setExportTo("");
      return `Wrote this book's return at ${end} to ${to}. Nothing is recorded; import it in the parent's book.`;
    });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Consolidation
        </h1>
      </header>
      <p className="summary">
        Each book exports a sealed return; the parent imports them, its own too. Ownership is 100 percent. Nothing is posted.
      </p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label="Consolidation">
          <div className="stat">
            <dt>Entity</dt>
            <dd className="stat-words">{view.entity_name}</dd>
          </div>
          <div className="stat">
            <dt>Group currency</dt>
            <dd className="stat-words">{view.currency}</dd>
          </div>
          <div className="stat">
            <dt>Returns</dt>
            <dd>{returns.length}</dd>
          </div>
          <div className="stat">
            <dt>Consolidations</dt>
            <dd>{consolidations.length}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Unmapped</dt>
            <dd className={sheet === null ? "stat-words" : undefined}>{sheet === null ? "No worksheet" : sheet.unmapped.length}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-label="Consolidations, returns and the chosen worksheet">
          <div className="pane-body">
            <h2 id="consolidation-list-title">
              Consolidations <span className="count">{consolidations.length}</span>
            </h2>
            {view !== undefined && consolidations.length === 0 ? <p className="pane-empty">No consolidation yet. Import the returns, then save one in the form.</p> : null}
          </div>
          {consolidations.length === 0 ? null : (
            <table aria-labelledby="consolidation-list-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Period end</th>
                  <th scope="col" className="amount">
                    Members
                  </th>
                  <th scope="col" className="amount">
                    Version
                  </th>
                </tr>
              </thead>
              <tbody>
                {consolidations.map((record) => (
                  <tr
                    key={record.consolidation_id}
                    tabIndex={0}
                    className={record.consolidation_id === sheet?.consolidation_id ? "row-action row-current" : "row-action"}
                    aria-label={`${record.name} at ${record.definition.period_end}, version ${record.version}. Press Enter to see its worksheet.`}
                    onClick={() => choose(record)}
                    onKeyDown={onEnter(() => choose(record))}
                  >
                    <th scope="row">{record.name}</th>
                    <td>{record.definition.period_end}</td>
                    <td className="amount">{record.definition.members.length}</td>
                    <td className="amount">{record.version}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}

          <div className="pane-body">
            <h2 id="consolidation-returns-title">
              Returns imported <span className="count">{returns.length}</span>
            </h2>
            {view !== undefined && returns.length === 0 ? <p className="pane-empty">No return imported yet. Import one in the form, this book's own too.</p> : null}
          </div>
          {returns.length === 0 ? null : (
            <table aria-labelledby="consolidation-returns-title">
              <thead>
                <tr>
                  <th scope="col">Entity</th>
                  <th scope="col">Currency</th>
                  <th scope="col">Period end</th>
                  <th scope="col">Imported</th>
                </tr>
              </thead>
              <tbody>
                {returns.map((record) => (
                  <tr key={record.sha256}>
                    <th scope="row">{record.entity_return.entity}</th>
                    <td>{record.entity_return.currency}</td>
                    <td>{record.entity_return.period_end}</td>
                    <td>
                      {record.imported_at} by {record.imported_by}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}

          <div className="pane-body">
            <h2 id="consolidation-sheet-title">
              {sheet === null ? "Worksheet" : `Worksheet: ${sheet.name}, version ${sheet.version}, at ${sheet.period_end} (${currency})`}
            </h2>
            {sheet === null ? <p className="pane-empty">Choose a consolidation to see its worksheet.</p> : null}
          </div>
          {sheet === null ? null : (
            <>
              <table aria-labelledby="consolidation-sheet-title">
                <thead>
                  <tr>
                    <th scope="col">Account</th>
                    {sheet.members.map((member) => (
                      <th scope="col" className="amount" key={member.sha256}>
                        {member.entity}
                      </th>
                    ))}
                    <th scope="col" className="amount">
                      Translation
                    </th>
                    <th scope="col" className="amount">
                      Eliminations
                    </th>
                    <th scope="col" className="amount">
                      Total
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {sheet.rows.map((row) => (
                    <tr key={row.code === null ? `label-${row.label}` : `code-${row.code}`}>
                      <th scope="row">{row.code === null ? row.label : `${row.code} ${row.label}`}</th>
                      {sheet.members.map((member, index) => (
                        <td className="amount" key={member.sha256}>
                          {row.entities[index]}
                        </td>
                      ))}
                      <td className="amount">{row.translation}</td>
                      <td className="amount">{row.eliminations}</td>
                      <td className="amount">{row.total}</td>
                    </tr>
                  ))}
                  <tr key="totals" className="total-line">
                    <th scope="row">{sheet.totals.label}</th>
                    {sheet.members.map((member, index) => (
                      <td className="amount" key={member.sha256}>
                        {sheet.totals.entities[index]}
                      </td>
                    ))}
                    <td className="amount">{sheet.totals.translation}</td>
                    <td className="amount">{sheet.totals.eliminations}</td>
                    <td className="amount">{sheet.totals.total}</td>
                  </tr>
                </tbody>
              </table>

              <div className="pane-body">
                <h2 id="consolidation-unmapped-title">
                  Unmapped accounts <span className="count">{sheet.unmapped.length}</span>
                </h2>
                {sheet.unmapped.length === 0 ? <p className="pane-empty">Every account is on a code of this chart.</p> : null}
              </div>
              {sheet.unmapped.length === 0 ? null : (
                <table aria-labelledby="consolidation-unmapped-title">
                  <thead>
                    <tr>
                      <th scope="col">Entity</th>
                      <th scope="col">Code</th>
                      <th scope="col">Name</th>
                      <th scope="col" className="amount">
                        Balance ({currency})
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {sheet.unmapped.map((account, index) => (
                      <tr key={`unmapped-${index}`}>
                        <th scope="row">{account.entity}</th>
                        <td>{account.code}</td>
                        <td>{account.name}</td>
                        <td className="amount">{account.balance}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}

              <div className="pane-body">
                <h2 id="consolidation-pairs-title">
                  Intercompany pairs <span className="count">{sheet.eliminations.length}</span>
                </h2>
                {sheet.eliminations.length === 0 ? <p className="pane-empty">No intercompany pair in this consolidation.</p> : null}
              </div>
              {sheet.eliminations.length === 0 ? null : (
                <table aria-labelledby="consolidation-pairs-title">
                  <thead>
                    <tr>
                      <th scope="col">Entity</th>
                      <th scope="col">Account</th>
                      <th scope="col">Counterpart</th>
                      <th scope="col">Counterpart account</th>
                      <th scope="col" className="amount">
                        Eliminated
                      </th>
                      <th scope="col" className="amount">
                        Difference
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {sheet.eliminations.map((pair, index) => (
                      <tr key={`pair-${index}`}>
                        <th scope="row">{pair.entity}</th>
                        <td>{pair.account}</td>
                        <td>{pair.counterpart}</td>
                        <td>{pair.counterpart_account}</td>
                        <td className="amount">{pair.eliminated}</td>
                        <td className="amount">{pair.difference}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}

              <div className="pane-body">
                <h2>Members</h2>
                {sheet.members.map((member) => (
                  <dl className="facts" key={member.sha256} aria-label={member.entity}>
                    <dt>Entity</dt>
                    <dd>
                      {member.entity}, {member.currency}
                    </dd>
                    <dt>Closing rate</dt>
                    <dd>{member.closing_rate}</dd>
                    <dt>Average rate</dt>
                    <dd>{member.average_rate}</dd>
                    <dt>Translation difference</dt>
                    <dd>
                      {member.translation_difference} {currency}
                    </dd>
                    <dt>Seal</dt>
                    <dd className="name">{member.sha256}</dd>
                  </dl>
                ))}
              </div>
            </>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The consolidation in the form, import and export">
          <form className="pane-body" onSubmit={save} aria-labelledby="consolidation-form-title">
            <h2 id="consolidation-form-title">{form.id === undefined ? "New consolidation" : `Consolidation: ${form.name}`}</h2>
            <div className="fields">
              <label className="wide">
                Name
                <input value={form.name} onChange={(event) => setForm({ ...form, name: event.target.value })} autoComplete="off" required />
              </label>
              <label className="wide">
                Period end
                <input placeholder="YYYY-MM-DD" autoComplete="off" value={form.periodEnd} onChange={(event) => setForm({ ...form, periodEnd: event.target.value })} required />
              </label>
            </div>

            <table className="grid" aria-label="Members">
              <thead>
                <tr>
                  <th scope="col">Member return</th>
                  <th scope="col" className="amount">
                    Closing rate
                  </th>
                  <th scope="col" className="amount">
                    Average rate
                  </th>
                  <th scope="col">
                    <span className="visually-hidden">Remove</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {form.members.map((member, index) => (
                  <tr key={member.key}>
                    <td>
                      <select value={member.sha256} onChange={(event) => chooseReturn(member, event.target.value)} aria-label={`Return of member ${index + 1}`}>
                        <option value="">Choose a return</option>
                        {returns
                          .filter((record) => record.sha256 === member.sha256 || !form.members.some((other) => other.sha256 === record.sha256))
                          .map((record) => (
                            <option key={record.sha256} value={record.sha256}>
                              {record.entity_return.entity}, {record.entity_return.currency}, {record.entity_return.period_end}
                            </option>
                          ))}
                      </select>
                    </td>
                    <td>
                      <input
                        className="amount"
                        value={member.closing}
                        onChange={(event) => editMember(member.key, { closing: event.target.value })}
                        autoComplete="off"
                        inputMode="decimal"
                        aria-label={`Closing rate of member ${index + 1}`}
                        aria-describedby="consolidation-rate-hint"
                      />
                    </td>
                    <td>
                      <input
                        className="amount"
                        value={member.average}
                        onChange={(event) => editMember(member.key, { average: event.target.value })}
                        autoComplete="off"
                        inputMode="decimal"
                        aria-label={`Average rate of member ${index + 1}`}
                        aria-describedby="consolidation-rate-hint"
                      />
                    </td>
                    <td>
                      <button type="button" aria-label={`Remove member ${index + 1}`} onClick={() => removeMember(member)}>
                        Remove
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <p id="consolidation-rate-hint" className="hint">
              A rate is {currency === "" ? "group" : currency} units per unit of the member's currency, above zero, up to ten decimals. Assets, liabilities and
              equity take the closing rate; income and expenses the average. A return in {currency === "" ? "the book's currency" : currency} takes 1.
            </p>
            <div className="actions">
              <button type="button" onClick={() => setForm({ ...form, members: [...form.members, blankMember()] })} disabled={form.members.length >= returns.length}>
                Add member
              </button>
            </div>

            <table className="grid" aria-label="Account mappings">
              <thead>
                <tr>
                  <th scope="col">Member</th>
                  <th scope="col">Its account</th>
                  <th scope="col">Account in this chart</th>
                  <th scope="col">
                    <span className="visually-hidden">Remove</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {form.mappings.map((mapping, index) => (
                  <tr key={mapping.key}>
                    <td>
                      <select
                        value={mapping.member}
                        onChange={(event) => editMapping(mapping.key, { member: event.target.value, memberCode: "" })}
                        aria-label={`Member of mapping ${index + 1}`}
                      >
                        <option value="">Choose a member</option>
                        {chosenMembers.map((member) => (
                          <option key={member.key} value={member.sha256}>
                            {entityOf(member.sha256)}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <select
                        value={mapping.memberCode}
                        onChange={(event) => editMapping(mapping.key, { memberCode: event.target.value })}
                        aria-label={`Member account of mapping ${index + 1}`}
                      >
                        <option value="">Choose its account</option>
                        {accountsOf(mapping.member).map((account) => (
                          <option key={account.code} value={account.code}>
                            {account.code} {account.name}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <select
                        value={mapping.groupCode}
                        onChange={(event) => editMapping(mapping.key, { groupCode: event.target.value })}
                        aria-label={`Account in this chart of mapping ${index + 1}`}
                      >
                        <option value="">Choose an account</option>
                        {accounts.map((account) => (
                          <option key={account.account_id} value={account.code}>
                            {account.code} {account.name}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <button
                        type="button"
                        aria-label={`Remove mapping ${index + 1}`}
                        onClick={() => setForm((current) => ({ ...current, mappings: current.mappings.filter((row) => row.key !== mapping.key) }))}
                      >
                        Remove
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <p className="hint">An account not mapped goes to the same code in this chart; a code this chart lacks goes to Unmapped.</p>
            <div className="actions">
              <button type="button" onClick={() => setForm({ ...form, mappings: [...form.mappings, blankMapping()] })} disabled={chosenMembers.length === 0}>
                Add mapping
              </button>
            </div>

            <table className="grid" aria-label="Intercompany pairs">
              <thead>
                <tr>
                  <th scope="col">Member</th>
                  <th scope="col">Account</th>
                  <th scope="col">Counterpart</th>
                  <th scope="col">Counterpart account</th>
                  <th scope="col">
                    <span className="visually-hidden">Remove</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {form.pairs.map((pair, index) => (
                  <tr key={pair.key}>
                    <td>
                      <select value={pair.member} onChange={(event) => editPair(pair.key, { member: event.target.value, account: "" })} aria-label={`Member of pair ${index + 1}`}>
                        <option value="">Choose a member</option>
                        {chosenMembers.map((member) => (
                          <option key={member.key} value={member.sha256}>
                            {entityOf(member.sha256)}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <select value={pair.account} onChange={(event) => editPair(pair.key, { account: event.target.value })} aria-label={`Account of pair ${index + 1}`}>
                        <option value="">Choose an account</option>
                        {accountsOf(pair.member).map((account) => (
                          <option key={account.code} value={account.code}>
                            {account.code} {account.name}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <select
                        value={pair.counterpart}
                        onChange={(event) => editPair(pair.key, { counterpart: event.target.value, counterpartAccount: "" })}
                        aria-label={`Counterpart of pair ${index + 1}`}
                      >
                        <option value="">Choose a member</option>
                        {chosenMembers.map((member) => (
                          <option key={member.key} value={member.sha256}>
                            {entityOf(member.sha256)}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <select
                        value={pair.counterpartAccount}
                        onChange={(event) => editPair(pair.key, { counterpartAccount: event.target.value })}
                        aria-label={`Counterpart account of pair ${index + 1}`}
                      >
                        <option value="">Choose an account</option>
                        {accountsOf(pair.counterpart).map((account) => (
                          <option key={account.code} value={account.code}>
                            {account.code} {account.name}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <button
                        type="button"
                        aria-label={`Remove pair ${index + 1}`}
                        onClick={() => setForm((current) => ({ ...current, pairs: current.pairs.filter((row) => row.key !== pair.key) }))}
                      >
                        Remove
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <p className="hint">A pair clears both balances; what they leave between them goes to Intercompany difference.</p>
            <div className="actions">
              <button type="button" onClick={() => setForm({ ...form, pairs: [...form.pairs, blankPair()] })} disabled={chosenMembers.length < 2}>
                Add pair
              </button>
              <button type="button" onClick={() => setForm(blankForm())} disabled={busy}>
                New consolidation
              </button>
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save consolidation
              </button>
            </div>
          </form>

          <form className="pane-body" onSubmit={importOne} aria-labelledby="consolidation-import-title">
            <h2 id="consolidation-import-title">Import a return</h2>
            <div className="fields">
              <label className="wide">
                Sealed return
                <input value={importPath} onChange={(event) => setImportPath(event.target.value)} autoComplete="off" required />
              </label>
            </div>
            <p className="hint">A return already imported is not imported twice.</p>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || importPath.trim() === ""}>
                Import the return
              </button>
            </div>
          </form>

          <form className="pane-body" onSubmit={exportOne} aria-labelledby="consolidation-export-title">
            <h2 id="consolidation-export-title">Export this book's return</h2>
            <div className="fields">
              <label className="wide">
                Period end
                <input placeholder="YYYY-MM-DD" autoComplete="off" value={exportEnd} onChange={(event) => setExportEnd(event.target.value)} required />
              </label>
              <label className="wide">
                Save to
                <input value={exportTo} onChange={(event) => setExportTo(event.target.value)} autoComplete="off" required />
              </label>
            </div>
            <p className="hint">Every balance up to the period end, sealed. A path that does not exist yet; nothing is recorded.</p>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || exportEnd === "" || exportTo.trim() === ""}>
                Export the return
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
