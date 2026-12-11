import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { HeldEntry } from "./generated/HeldEntry";
import type { JournalAuditView } from "./generated/JournalAuditView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Range = { from: string; to: string };

// The reason for one held journal as the person types it.
type Form = { documentId: string; text: string };

const onEnter = (act: () => void) => (event: KeyboardEvent) => {
  if (event.key === "Enter") {
    event.preventDefault();
    act();
  }
};

// The Continuous audit screen: the kernel's tests over the journals of a range
// of dates, the journals they hold, and the reason a person gives for each.
// A review adds a version of the reason; nothing here posts. Every amount and
// count is the kernel's, but for the length of the list on screen.
export function ContinuousAuditScreen({ active, titleId }: ScreenProps) {
  const [view, setView] = useState<JournalAuditView | undefined>(undefined);
  const [typed, setTyped] = useState<Range>({ from: "", to: "" });
  // The test whose held entries are listed; none lists them all.
  const [testId, setTestId] = useState<string | undefined>(undefined);
  const [form, setForm] = useState<Form | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the audit requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // The id of the element that takes focus after the next render.
  const focusTarget = useRef<string | undefined>(undefined);

  const load = useCallback(async (from: string | null, to: string | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "journal_audit", args: { from, to } }, "journal_audit");
    if (turn !== asked.current) {
      return undefined;
    }
    if (!reply.ok) {
      // The audit on screen stays: a refused range changed nothing.
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return undefined;
    }
    setView(reply.value);
    setTyped({ from: reply.value.from, to: reply.value.to });
    return reply.value;
  }, []);

  // On activation the kernel picks the range: the month of today.
  useEffect(() => {
    if (active) {
      void load(null, null);
    }
  }, [active, load]);

  useEffect(() => {
    if (focusTarget.current !== undefined) {
      document.getElementById(focusTarget.current)?.focus();
      focusTarget.current = undefined;
    }
  });

  const tests = view?.tests ?? [];
  const entries = (view?.entries ?? []).filter((entry) => testId === undefined || entry.tests.includes(testId));
  // An entry that is no longer listed is not shown and cannot be reviewed.
  const chosen = form === undefined ? undefined : entries.find((entry) => entry.document_id === form.documentId);

  const show = async () => {
    // Two empty dates ask for the kernel's own range; one empty date is the kernel's to refuse.
    const blank = typed.from === "" && typed.to === "";
    const next = await load(blank ? null : typed.from, blank ? null : typed.to);
    if (next !== undefined) {
      setNotice(NO_NOTICE);
    }
  };

  const choose = (entry: HeldEntry) => {
    focusTarget.current = "audit-reason";
    setForm({ documentId: entry.document_id, text: "" });
    setNotice({ kind: "done", text: `Loaded ${entry.reference} into the form.` });
  };

  const review = (event: FormEvent) => {
    event.preventDefault();
    if (view === undefined || form === undefined || chosen === undefined || inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    void (async () => {
      try {
        const reply = await send(
          { command: "review_audit_entry", args: { document_id: form.documentId, reason: form.text } },
          "audit_entry_reviewed",
        );
        if (!reply.ok) {
          setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
          return;
        }
        setNotice({
          kind: "done",
          text: `Marked ${chosen.reference} as reviewed, version ${reply.value.version}. Nothing is posted.`,
        });
        // Another entry chosen while the request was in flight keeps its text.
        setForm((current) => (current?.documentId === form.documentId ? { ...current, text: "" } : current));
        await load(view.from, view.to);
      } finally {
        inFlight.current = false;
        setBusy(false);
      }
    })();
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Continuous audit
        </h1>
        <label className="page-head-field">
          From
          <input
            value={typed.from}
            onChange={(event) => setTyped((current) => ({ ...current, from: event.target.value }))}
            placeholder="YYYY-MM-DD"
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
        <label className="page-head-field">
          To
          <input
            value={typed.to}
            onChange={(event) => setTyped((current) => ({ ...current, to: event.target.value }))}
            placeholder="YYYY-MM-DD"
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
        <button type="button" className="primary" onClick={() => void show()} disabled={busy}>
          Show
        </button>
      </header>
      <p className="summary">Nothing here posts.</p>
      <Notices notice={notice} />
      {view?.truncated ? <p className="hint">Too many journals to test in one run; narrow the dates.</p> : null}

      {view === undefined ? null : (
        <dl className="stats" aria-label={`Journals of ${view.from} to ${view.to}`}>
          <div className="stat">
            <dt>Tested</dt>
            <dd>{view.tested}</dd>
          </div>
          <div className="stat">
            <dt>Held</dt>
            <dd>{view.held}</dd>
          </div>
          <div className="stat">
            <dt>Reviewed</dt>
            <dd>{view.reviewed}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Still open</dt>
            <dd>{view.open}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="audit-tests-title">
          <div className="pane-body">
            <h2 id="audit-tests-title">Tests</h2>
          </div>
          {tests.length === 0 ? null : (
            <table aria-labelledby="audit-tests-title">
              <thead>
                <tr>
                  <th scope="col">Test</th>
                  <th scope="col">Looks for</th>
                  <th scope="col" className="amount">
                    Held
                  </th>
                </tr>
              </thead>
              <tbody>
                {tests.map((test) => {
                  const current = test.id === testId;
                  const toggle = () => setTestId(current ? undefined : test.id);
                  return (
                    <tr
                      key={test.id}
                      tabIndex={0}
                      className={current ? "row-action row-current" : "row-action"}
                      aria-label={`${test.name}: ${test.held} held. Press Enter to list ${current ? "every held entry" : "only its entries"}.`}
                      onClick={toggle}
                      onKeyDown={onEnter(toggle)}
                    >
                      <th scope="row">{test.name}</th>
                      <td>{test.sentence}</td>
                      <td className="amount">{test.held}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-labelledby="audit-held-title">
          <div className="pane-body">
            <h2 id="audit-held-title">
              Held entries <span className="count">{entries.length}</span>
            </h2>
            {view !== undefined && entries.length === 0 ? (
              <p className="pane-empty">
                {view.entries.length === 0 ? "No journal is held." : "This test holds no journal."}
              </p>
            ) : null}
          </div>
          {entries.length === 0 ? null : (
            <table aria-labelledby="audit-held-title">
              <thead>
                <tr>
                  <th scope="col">Reference</th>
                  <th scope="col">Date</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col">Posted by</th>
                  <th scope="col">Status</th>
                </tr>
              </thead>
              <tbody>
                {entries.map((entry) => (
                  <tr
                    key={entry.document_id}
                    tabIndex={0}
                    className={entry.document_id === chosen?.document_id ? "row-action row-current" : "row-action"}
                    aria-label={`${entry.reference}, ${entry.date}, ${entry.amount}, ${entry.review === null ? "Open" : "Reviewed"}. Press Enter to review it.`}
                    onClick={() => choose(entry)}
                    onKeyDown={onEnter(() => choose(entry))}
                  >
                    <th scope="row">{entry.reference}</th>
                    <td>{entry.date}</td>
                    <td className="amount">{entry.amount}</td>
                    <td>{entry.posted_by}</td>
                    <td>
                      {entry.review === null ? (
                        <span className="status status-fail">Open</span>
                      ) : (
                        <span className="status status-pass">Reviewed</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {form === undefined || chosen === undefined ? null : (
            <form className="pane-body" onSubmit={review} aria-labelledby="audit-form-title">
              <h2 id="audit-form-title">{chosen.reference}</h2>
              <p>
                {tests
                  .filter((test) => chosen.tests.includes(test.id))
                  .map((test) => (
                    <span key={test.id} className="chip chip-outline">
                      {test.name}
                    </span>
                  ))}
              </p>
              {chosen.review === null ? null : (
                <p id="audit-reason-hint" className="hint">
                  Reviewed by {chosen.review.reviewed_by} at {chosen.review.reviewed_at}: {chosen.review.reason}
                </p>
              )}
              <div className="fields">
                <label className="wide">
                  Reason
                  <textarea
                    id="audit-reason"
                    value={form.text}
                    onChange={(event) => setForm({ ...form, text: event.target.value })}
                    rows={4}
                    aria-describedby={chosen.review === null ? undefined : "audit-reason-hint"}
                  />
                </label>
              </div>
              <div className="actions">
                <button type="submit" className="primary" disabled={busy}>
                  Mark as reviewed
                </button>
              </div>
            </form>
          )}
        </aside>
      </div>
    </main>
  );
}
