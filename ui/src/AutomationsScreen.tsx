import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { RecurringJournalRecord } from "./generated/RecurringJournalRecord";
import type { RecurringRunView } from "./generated/RecurringRunView";
import type { RecurringSchedule } from "./generated/RecurringSchedule";
import { blankLine, isBlank, JournalLines } from "./JournalLines";
import type { Line } from "./JournalLines";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The days of a month as the select shows them; the chosen day is the
// option's place in this list, never text turned into a number.
const DAYS = Array.from({ length: 31 }, (_, index) => String(index + 1));

type Form = {
  recurringId: string | undefined;
  version: number | undefined;
  name: string;
  narrative: string;
  monthly: boolean;
  day: number;
  firstDate: string;
  lastDate: string;
  enabled: boolean;
  lines: Line[];
};

function freshForm(): Form {
  return {
    recurringId: undefined,
    version: undefined,
    name: "",
    narrative: "",
    monthly: true,
    day: 1,
    firstDate: today(),
    lastDate: "",
    enabled: true,
    lines: [blankLine(), blankLine()],
  };
}

function formOf(record: RecurringJournalRecord): Form {
  return {
    recurringId: record.recurring_id,
    version: record.version,
    name: record.name,
    narrative: record.narrative,
    monthly: record.schedule.kind === "monthly",
    day: record.schedule.kind === "monthly" ? record.schedule.day : 1,
    firstDate: record.first_date,
    lastDate: record.last_date,
    enabled: record.enabled,
    lines: record.lines.map((line) => ({ key: crypto.randomUUID(), ...line })),
  };
}

function scheduleText(schedule: RecurringSchedule): string {
  return schedule.kind === "monthly" ? `Every month, day ${schedule.day}` : "Every week";
}

// The Recurring journals screen: journals a person wrote once, with the
// dates they fall on. A save adds a version. A run only makes ordinary
// journal drafts for the Journal entry screen; nothing here posts, and every
// amount is the text a person typed. Every count is a list's length.
export function AutomationsScreen({ active, titleId }: ScreenProps) {
  const [journals, setJournals] = useState<RecurringJournalRecord[]>([]);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [form, setForm] = useState<Form>(freshForm);
  const [asAt, setAsAt] = useState(today);
  const [run, setRun] = useState<RecurringRunView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // The id of the element that takes focus after the next render.
  const focusTarget = useRef<string | undefined>(undefined);

  const reload = useCallback(async () => {
    const [journalReply, accountReply] = await Promise.all([
      send({ command: "list_recurring_journals", args: {} }, "recurring_journal_list"),
      send({ command: "list_accounts", args: {} }, "account_list"),
    ]);
    if (journalReply.ok) {
      setJournals(journalReply.value);
    } else {
      setNotice({ kind: "refused", code: journalReply.code, detail: journalReply.detail });
    }
    if (accountReply.ok) {
      setAccounts(accountReply.value);
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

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

  const editLine = (key: string, changes: Partial<Line>) =>
    setForm((current) => ({
      ...current,
      lines: current.lines.map((line) => (line.key === key ? { ...line, ...changes } : line)),
    }));

  const addLine = () => {
    const line = blankLine();
    focusTarget.current = `line-account-${line.key}`;
    setForm((current) => ({ ...current, lines: [...current.lines, line] }));
  };

  // Focus goes to the line that takes the removed one's place, or to the
  // Name field when no line is left: never to the page body.
  const removeLine = (index: number) => {
    const removed = form.lines[index];
    if (removed === undefined) {
      return;
    }
    const neighbour = form.lines[index + 1] ?? form.lines[index - 1];
    focusTarget.current = neighbour === undefined ? "recurring-name" : `line-account-${neighbour.key}`;
    setForm((current) => ({ ...current, lines: current.lines.filter((line) => line.key !== removed.key) }));
  };

  const incomplete = form.name.trim() === "" || form.firstDate.trim() === "";

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (incomplete) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_recurring_journal",
          args: {
            recurring_id: form.recurringId,
            name: form.name,
            narrative: form.narrative,
            // A line left wholly blank is not part of the journal.
            lines: form.lines
              .filter((line) => !isBlank(line))
              .map(({ account_id, debit, credit, narrative }) => ({ account_id, debit, credit, narrative })),
            schedule: form.monthly ? { kind: "monthly", day: form.day } : { kind: "weekly" },
            first_date: form.firstDate,
            last_date: form.lastDate,
            enabled: form.enabled,
          },
        },
        "recurring_journal",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.recurringId !== undefined && reply.value.version === form.version;
      setForm(formOf(reply.value));
      if (unchanged) {
        setNotice({ kind: "done", text: `Nothing changed; ${reply.value.name} stays at version ${reply.value.version}.` });
      } else {
        // What an earlier run found belongs to the earlier version.
        setRun(undefined);
        setNotice({ kind: "done", text: `Saved ${reply.value.name}, version ${reply.value.version}. Nothing is posted.` });
      }
      await reload();
    });
  };

  const runDue = (dryRun: boolean) =>
    guarded(async () => {
      const reply = await send({ command: "run_recurring_journals", args: { as_at: asAt, dry_run: dryRun } }, "recurring_run");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setRun(reply.value);
      const created = reply.value.due.filter((due) => due.draft_id !== null).length;
      setNotice({
        kind: "done",
        text: reply.value.dry_run
          ? `Dry run as at ${reply.value.as_at}: ${reply.value.due.length} draft(s) are due. Nothing was written.`
          : `Created ${created} draft(s). Nothing is posted: they wait on the Journal entry screen for a person to post each one.`,
      });
    });

  const startNew = () => {
    setForm(freshForm());
    document.getElementById("recurring-name")?.focus();
  };

  const load = (journal: RecurringJournalRecord) => {
    setForm(formOf(journal));
    setNotice({ kind: "done", text: `Loaded ${journal.name} into the form.` });
    document.getElementById("recurring-name")?.focus();
  };

  const activeAccounts = accounts.filter((account) => account.active);
  const accountLabel = (accountId: string) => {
    const account = accounts.find((candidate) => candidate.account_id === accountId);
    return account === undefined ? accountId : `${account.code} ${account.name}`;
  };
  const created = run === undefined ? [] : run.due.filter((due) => due.draft_id !== null);

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Recurring journals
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
        <button type="button" onClick={() => void runDue(true)} disabled={busy || asAt.trim() === ""}>
          Dry run
        </button>
        <button type="button" className="primary" onClick={() => void runDue(false)} disabled={busy || asAt.trim() === ""}>
          Create the drafts that are due
        </button>
      </header>
      <p className="summary">
        A recurring journal prepares journal drafts on its dates. Nothing is posted here: each draft appears under Drafts
        on the Journal entry screen, where a person posts it.
      </p>
      <Notices notice={notice} />

      {run === undefined ? null : (
        <dl className="stats" aria-label={run.dry_run ? "What the dry run found" : "What the run made"}>
          <div className="stat">
            <dt>Due</dt>
            <dd>{run.due.length}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Created</dt>
            <dd>{created.length}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="recurring-title">
          <div className="pane-body">
            <h2 id="recurring-title">
              Recurring journals <span className="count">{journals.length}</span>
            </h2>
            {journals.length === 0 ? <p className="pane-empty">No recurring journals yet. Write the first one in the form.</p> : null}
            <div className="actions">
              <button type="button" onClick={startNew}>
                New recurring journal
              </button>
            </div>
          </div>
          {journals.length === 0 ? null : (
            <table aria-labelledby="recurring-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Schedule</th>
                  <th scope="col">First date</th>
                  <th scope="col">Switched</th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {journals.map((journal) => (
                  <tr
                    key={journal.recurring_id}
                    tabIndex={0}
                    className={journal.recurring_id === form.recurringId ? "row-action row-current" : "row-action"}
                    aria-label={`Recurring journal ${journal.name}. Press Enter to load it into the form.`}
                    onClick={() => load(journal)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        load(journal);
                      }
                    }}
                  >
                    <th scope="row">{journal.name}</th>
                    <td>{scheduleText(journal.schedule)}</td>
                    <td>{journal.first_date}</td>
                    <td>{journal.enabled ? "On" : "Off"}</td>
                    <td>
                      <span className="count">{journal.version}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {run === undefined ? null : (
            <>
              <div className="pane-body">
                <h2 id="recurring-due-title">
                  {run.dry_run ? "Due" : "Drafts made"} as at {run.as_at} <span className="count">{run.due.length}</span>
                </h2>
                <p className="summary">
                  {run.dry_run
                    ? "Dry run: nothing was written."
                    : run.due.length === 0
                      ? "Nothing was due, so no draft was made."
                      : "Drafts created. Post them on the Journal entry screen."}
                </p>
                {run.capped.map((name, index) => (
                  <p key={`${index}:${name}`} className="summary">
                    More are due for {name}. {run.dry_run ? "A run creates the earliest 24." : "Run again to create the next 24."}
                  </p>
                ))}
              </div>
              {run.due.length === 0 ? null : (
                <table aria-labelledby="recurring-due-title">
                  <thead>
                    <tr>
                      <th scope="col">Recurring journal</th>
                      <th scope="col">Date</th>
                    </tr>
                  </thead>
                  <tbody>
                    {run.due.map((due) => (
                      <tr key={`${due.recurring_id}:${due.date}`}>
                        <th scope="row">{due.name}</th>
                        <td>{due.date}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The recurring journal in the form">
          <form className="pane-body" onSubmit={save} aria-labelledby="recurring-form-title">
            <h2 id="recurring-form-title">
              {form.recurringId === undefined ? "New recurring journal" : `${form.name}, version ${form.version}`}
            </h2>
            <div className="fields">
              <label className="wide">
                Name
                <input id="recurring-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
              </label>
              <label className="wide">
                Narrative
                <input value={form.narrative} onChange={(event) => edit({ narrative: event.target.value })} autoComplete="off" />
              </label>
              <label>
                Schedule
                <select value={form.monthly ? "monthly" : "weekly"} onChange={(event) => edit({ monthly: event.target.value === "monthly" })}>
                  <option value="monthly">Every month</option>
                  <option value="weekly">Every week</option>
                </select>
              </label>
              {form.monthly ? (
                <>
                  <label>
                    Day of month
                    <select
                      value={DAYS[form.day - 1]}
                      onChange={(event) => edit({ day: event.target.selectedIndex + 1 })}
                      aria-describedby="recurring-day-hint"
                    >
                      {DAYS.map((day) => (
                        <option key={day} value={day}>
                          {day}
                        </option>
                      ))}
                    </select>
                  </label>
                  <p id="recurring-day-hint" className="hint">
                    The last day is used in a shorter month
                  </p>
                </>
              ) : null}
              <label>
                First date
                <input
                  value={form.firstDate}
                  onChange={(event) => edit({ firstDate: event.target.value })}
                  placeholder="YYYY-MM-DD"
                  autoComplete="off"
                  inputMode="numeric"
                  required
                />
              </label>
              <label>
                Last date (optional)
                <input
                  value={form.lastDate}
                  onChange={(event) => edit({ lastDate: event.target.value })}
                  placeholder="YYYY-MM-DD"
                  autoComplete="off"
                  inputMode="numeric"
                />
              </label>
              <label className="inline">
                <input type="checkbox" checked={form.enabled} onChange={(event) => edit({ enabled: event.target.checked })} />
                Switched on
              </label>
            </div>
            <JournalLines
              lines={form.lines}
              activeAccounts={activeAccounts}
              accountLabel={accountLabel}
              editLine={editLine}
              addLine={addLine}
              removeLine={removeLine}
            />
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
