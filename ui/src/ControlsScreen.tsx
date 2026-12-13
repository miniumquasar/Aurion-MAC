import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AttachmentRecord } from "./generated/AttachmentRecord";
import type { ControlDefinition } from "./generated/ControlDefinition";
import type { ControlEntry } from "./generated/ControlEntry";
import type { ControlFrequency } from "./generated/ControlFrequency";
import type { ControlsView } from "./generated/ControlsView";
import type { ControlStatus } from "./generated/ControlStatus";
import type { DocumentRecord } from "./generated/DocumentRecord";
import type { FiscalYearRecord } from "./generated/FiscalYearRecord";
import type { Role } from "./generated/Role";
import type { TestOutcome } from "./generated/TestOutcome";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { useAppState } from "./session";

const FREQUENCY_LABEL: Record<ControlFrequency, string> = { monthly: "Monthly", quarterly: "Quarterly", yearly: "Yearly" };
const FREQUENCIES = Object.keys(FREQUENCY_LABEL) as ControlFrequency[];

const ROLE_LABEL: Record<Role, string> = { owner: "Owner", reviewer: "Reviewer", preparer: "Preparer", viewer: "Viewer" };
const ROLES = Object.keys(ROLE_LABEL) as Role[];

const OUTCOME_LABEL: Record<TestOutcome, string> = { passed: "Passed", failed: "Failed" };
const OUTCOME_CLASS: Record<TestOutcome, string> = { passed: "status status-pass", failed: "status status-fail" };

const STATUS_CLASS: Record<ControlStatus, string> = {
  passed: "status status-pass",
  failed: "status status-fail",
  overdue: "status status-fail",
  due: "status status-pending",
  off: "status status-pending",
};

const EMPTY_DEFINITION: ControlDefinition = {
  objective: "",
  risk: "",
  owner_role: "owner",
  frequency: "monthly",
  key_control: false,
  enabled: true,
};

// The control in the editor; controlId null is a new control.
type Form = { controlId: string | null; version: number | undefined; name: string; definition: ControlDefinition };

const EMPTY_FORM: Form = { controlId: null, version: undefined, name: "", definition: EMPTY_DEFINITION };

function formOf(entry: ControlEntry): Form {
  return { controlId: entry.control_id, version: entry.version, name: entry.name, definition: entry.definition };
}

// A test as the person writes it; "" is nothing chosen yet.
type TestForm = { testedOn: string; outcome: TestOutcome | ""; evidence: string; documentId: string; attachmentId: string };

const blankTest = (): TestForm => ({ testedOn: today(), outcome: "", evidence: "", documentId: "", attachmentId: "" });

const onEnter = (act: () => void) => (event: KeyboardEvent) => {
  if (event.key === "Enter") {
    event.preventDefault();
    act();
  }
};

// The Controls screen: the controls a person wrote, where each stands in the
// period that holds the month shown, the tests recorded against them, and the
// Owner's certification of the month. A save adds a version; a test and a
// certification are records. Nothing here posts, and every count and status is
// the kernel's.
export function ControlsScreen({ active, titleId }: ScreenProps) {
  const { session } = useAppState();
  const isOwner = session?.role === "owner";
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [years, setYears] = useState<FiscalYearRecord[] | undefined>(undefined);
  const [yearId, setYearId] = useState("");
  const [view, setView] = useState<ControlsView | undefined>(undefined);
  const [form, setForm] = useState<Form>(EMPTY_FORM);
  const [test, setTest] = useState<TestForm>(blankTest);
  const [documents, setDocuments] = useState<DocumentRecord[]>([]);
  const [files, setFiles] = useState<AttachmentRecord[]>([]);
  const [statement, setStatement] = useState("");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the view requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // The month on screen, read again when the screen is shown again; null lets the kernel choose.
  const shownMonth = useRef<string | null>(null);

  const show = useCallback((next: ControlsView) => {
    shownMonth.current = next.month.label;
    setView(next);
  }, []);

  const load = useCallback(
    async (fiscalYearId: string, month: string | null) => {
      const turn = asked.current + 1;
      asked.current = turn;
      const reply = await send({ command: "controls", args: { fiscal_year_id: fiscalYearId, month } }, "controls");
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
    void (async () => {
      const [list, docs] = await Promise.all([
        send({ command: "list_fiscal_years", args: {} }, "fiscal_year_list"),
        send({ command: "list_documents", args: {} }, "document_list"),
      ]);
      if (docs.ok) {
        setDocuments(docs.value);
      } else {
        setNotice({ kind: "refused", code: docs.code, detail: docs.detail });
      }
      // A refused year list matters more, so its notice replaces the documents' one.
      if (!list.ok) {
        setNotice({ kind: "refused", code: list.code, detail: list.detail });
        return;
      }
      setYears(list.value.years);
      // The years come oldest first; the latest is the one chosen first.
      setYearId((current) => (current === "" ? (list.value.years.at(-1)?.fiscal_year_id ?? "") : current));
    })();
  }, [active]);

  // On activation and on a change of year the view is read; the kernel picks the month the first time.
  useEffect(() => {
    if (active && yearId !== "") {
      void load(yearId, shownMonth.current);
    }
  }, [active, yearId, load]);

  // The files of the document chosen for a test.
  useEffect(() => {
    if (test.documentId === "") {
      setFiles([]);
      return;
    }
    let current = true;
    void (async () => {
      const reply = await send({ command: "list_attachments", args: { target_kind: "document", target_id: test.documentId } }, "attachment_list");
      if (!current) {
        return;
      }
      if (reply.ok) {
        setFiles(reply.value);
      } else {
        setFiles([]);
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    })();
    return () => {
      current = false;
    };
  }, [test.documentId]);

  const guarded = async (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    // A write overtakes a month still being read, so its reply lands on the month it was for.
    asked.current += 1;
    setBusy(true);
    try {
      await work();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const entries = view?.entries ?? [];
  const chosen = form.controlId === null ? undefined : entries.find((entry) => entry.control_id === form.controlId);
  const incomplete = form.name.trim() === "" || form.definition.objective.trim() === "" || form.definition.risk.trim() === "";
  const testIncomplete = test.testedOn === "" || test.outcome === "" || test.evidence.trim() === "";
  const certification = view?.certification ?? null;
  const blocking = view?.blocking ?? [];
  const canCertify = isOwner && view !== undefined && view.month_ended && blocking.length === 0 && statement.trim() !== "";
  const nothingToShow = years !== undefined && years.length === 0 ? "No fiscal year yet. Add one on the Periods and lock screen." : "Nothing to show.";

  const define = (changes: Partial<ControlDefinition>) =>
    setForm((current) => ({ ...current, definition: { ...current.definition, ...changes } }));

  const startNew = () => {
    setForm(EMPTY_FORM);
    setTest(blankTest());
    document.getElementById("control-name")?.focus();
  };

  const choose = (entry: ControlEntry) => {
    if (entry.control_id !== form.controlId) {
      setTest(blankTest());
    }
    setForm(formOf(entry));
    document.getElementById("control-name")?.focus();
  };

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (view === undefined || incomplete) {
      return;
    }
    void guarded(async () => {
      const reply = await send(
        {
          command: "save_control",
          args: { fiscal_year_id: view.fiscal_year_id, month: view.month.label, control_id: form.controlId, name: form.name, definition: form.definition },
        },
        "controls",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      show(reply.value);
      // A new control takes the next id, so it is listed last.
      const saved =
        form.controlId === null ? reply.value.entries.at(-1) : reply.value.entries.find((entry) => entry.control_id === form.controlId);
      if (saved === undefined) {
        return;
      }
      setForm(formOf(saved));
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      setNotice({
        kind: "done",
        text:
          form.controlId !== null && saved.version === form.version
            ? `Nothing changed; control ${saved.name} stays at version ${saved.version}.`
            : `Saved control ${saved.name}, version ${saved.version}. Nothing is posted.`,
      });
    });
  };

  const record = (event: FormEvent) => {
    event.preventDefault();
    if (view === undefined || chosen === undefined || test.outcome === "" || testIncomplete) {
      return;
    }
    const { control_id, name } = chosen;
    const outcome = test.outcome;
    void guarded(async () => {
      const reply = await send(
        {
          command: "record_control_test",
          args: {
            fiscal_year_id: view.fiscal_year_id,
            month: view.month.label,
            control_id,
            tested_on: test.testedOn,
            outcome,
            evidence: test.evidence,
            attachment_id: test.attachmentId === "" ? null : test.attachmentId,
          },
        },
        "controls",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      show(reply.value);
      setTest(blankTest());
      const after = reply.value.entries.find((entry) => entry.control_id === control_id);
      setNotice({
        kind: "done",
        text: `Recorded a test of ${name} for ${reply.value.month.label}.${after === undefined ? "" : ` ${after.status_text}.`} Nothing is posted.`,
      });
    });
  };

  const certify = () => {
    if (view === undefined || !canCertify) {
      return;
    }
    const { fiscal_year_id, month } = view;
    void guarded(async () => {
      const reply = await send({ command: "certify_controls", args: { fiscal_year_id, month: month.label, statement } }, "controls");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        // What was shown may have changed since: read the month again.
        await load(fiscal_year_id, month.label);
        return;
      }
      show(reply.value);
      setStatement("");
      setNotice({ kind: "done", text: `Certified ${month.label}. Nothing is posted.` });
    });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Controls
        </h1>
        {years === undefined || years.length === 0 ? null : (
          <label className="page-head-field">
            Fiscal year
            <select
              value={yearId}
              disabled={busy}
              onChange={(event) => {
                // The view, the month and the statement belong to the year they were read for.
                shownMonth.current = null;
                setView(undefined);
                setStatement("");
                setYearId(event.target.value);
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
        {view === undefined ? null : (
          <>
            <label className="page-head-field">
              Month
              <select
                value={view.month.label}
                disabled={busy}
                onChange={(event) => {
                  setStatement("");
                  void load(yearId, event.target.value);
                }}
              >
                {view.months.map((month) => (
                  <option key={month.label} value={month.label}>
                    {month.label}
                  </option>
                ))}
              </select>
            </label>
            <span className={certification === null ? "status status-pending" : "status status-pass"}>
              {certification === null ? "Not certified" : "Certified"}
            </span>
          </>
        )}
      </header>
      <p className="summary">Nothing is posted.</p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label={`Controls for ${view.month.label}`}>
          <div className="stat">
            <dt>Controls switched on</dt>
            <dd>{view.controls}</dd>
          </div>
          <div className="stat">
            <dt>Passed</dt>
            <dd>{view.passed}</dd>
          </div>
          <div className="stat">
            <dt>Failed</dt>
            <dd>{view.failed}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Overdue</dt>
            <dd>{view.overdue}</dd>
          </div>
          <div className="stat">
            <dt>Certification</dt>
            <dd className="stat-words">{certification === null ? "Not certified" : "Certified"}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="controls-list-title">
          <div className="pane-body">
            <h2 id="controls-list-title">
              Controls <span className="count">{entries.length}</span>
            </h2>
            {view === undefined ? <p className="pane-empty">{nothingToShow}</p> : null}
            {view !== undefined && entries.length === 0 ? <p className="pane-empty">No control yet. Write the first one in the form.</p> : null}
            <div className="actions">
              <button type="button" onClick={startNew}>
                New control
              </button>
            </div>
          </div>
          {entries.length === 0 ? null : (
            <table aria-labelledby="controls-list-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Frequency</th>
                  <th scope="col">Key</th>
                  <th scope="col">Owner role</th>
                  <th scope="col">Status</th>
                </tr>
              </thead>
              <tbody>
                {entries.map((entry) => (
                  <tr
                    key={entry.control_id}
                    tabIndex={0}
                    className={entry === chosen ? "row-action row-current" : "row-action"}
                    aria-label={`Control ${entry.name}, version ${entry.version}. ${entry.status_text}. Press Enter to load it into the form.`}
                    onClick={() => choose(entry)}
                    onKeyDown={onEnter(() => choose(entry))}
                  >
                    <th scope="row">{entry.name}</th>
                    <td>{FREQUENCY_LABEL[entry.definition.frequency]}</td>
                    <td>{entry.definition.key_control ? "Yes" : "No"}</td>
                    <td>{ROLE_LABEL[entry.definition.owner_role]}</td>
                    <td>
                      <span className={STATUS_CLASS[entry.status]}>{entry.status_text}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}

          {view === undefined ? null : (
            <div className="pane-body">
              <h2 id="controls-certify-title">Certification of {view.month.label}</h2>
              {certification !== null ? (
                <>
                  <p>{certification.statement}</p>
                  <p className="hint">
                    Certified by {certification.certified_by} at {certification.certified_at}.
                  </p>
                </>
              ) : (
                <>
                  <div id="controls-certify-hint">
                    {view.month_ended ? null : <p className="hint">The month ends on {view.month.to}; it can be certified after that day.</p>}
                    {blocking.length === 0 ? null : (
                      <p className="hint">Key controls overdue or failed: {blocking.join(", ")}. The month cannot be certified until each passes.</p>
                    )}
                    {isOwner ? null : <p className="hint">Only an Owner certifies a month.</p>}
                  </div>
                  <div className="fields">
                    <label className="wide">
                      Statement
                      <textarea value={statement} onChange={(event) => setStatement(event.target.value)} rows={3} />
                    </label>
                  </div>
                  <div className="actions">
                    <button type="button" className="primary" onClick={certify} disabled={busy || !canCertify} aria-describedby="controls-certify-hint">
                      Certify {view.month.label}
                    </button>
                  </div>
                </>
              )}
            </div>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The control in the form">
          <form className="pane-body" onSubmit={save} aria-labelledby="control-form-title">
            <h2 id="control-form-title">{form.controlId === null ? "New control" : `Control ${form.name}, version ${form.version}`}</h2>
            <div className="fields">
              <label className="wide">
                Name
                <input id="control-name" value={form.name} onChange={(event) => setForm({ ...form, name: event.target.value })} autoComplete="off" required />
              </label>
              <label className="wide">
                Objective
                <textarea value={form.definition.objective} onChange={(event) => define({ objective: event.target.value })} rows={3} required />
              </label>
              <label className="wide">
                Risk addressed
                <textarea value={form.definition.risk} onChange={(event) => define({ risk: event.target.value })} rows={3} required />
              </label>
              <label>
                Owner role
                <select value={form.definition.owner_role} onChange={(event) => define({ owner_role: event.target.value as Role })}>
                  {ROLES.map((role) => (
                    <option key={role} value={role}>
                      {ROLE_LABEL[role]}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Frequency
                <select value={form.definition.frequency} onChange={(event) => define({ frequency: event.target.value as ControlFrequency })}>
                  {FREQUENCIES.map((frequency) => (
                    <option key={frequency} value={frequency}>
                      {FREQUENCY_LABEL[frequency]}
                    </option>
                  ))}
                </select>
              </label>
              <label className="inline">
                <input type="checkbox" checked={form.definition.key_control} onChange={(event) => define({ key_control: event.target.checked })} />
                Key control
              </label>
              <label className="inline">
                <input type="checkbox" checked={form.definition.enabled} onChange={(event) => define({ enabled: event.target.checked })} />
                Switched on
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || incomplete || view === undefined}>
                Save as a new version
              </button>
            </div>
          </form>

          {chosen === undefined ? null : (
            <>
              <div className="pane-body">
                <h2 id="control-tests-title">
                  Tests of {chosen.name} for {chosen.window_from} to {chosen.window_to}{" "}
                  <span className={STATUS_CLASS[chosen.status]}>{chosen.status_text}</span>
                </h2>
                {chosen.tests.length === 0 ? <p className="pane-empty">No test recorded for this period.</p> : null}
              </div>
              {chosen.tests.length === 0 ? null : (
                <table aria-labelledby="control-tests-title">
                  <thead>
                    <tr>
                      <th scope="col">Test</th>
                      <th scope="col">Date</th>
                      <th scope="col">Outcome</th>
                      <th scope="col">Evidence</th>
                      <th scope="col">File</th>
                      <th scope="col">Resolved</th>
                      <th scope="col">By</th>
                    </tr>
                  </thead>
                  <tbody>
                    {chosen.tests.map((item) => (
                      <tr key={item.test_no}>
                        <th scope="row">{item.test_no}</th>
                        <td>{item.tested_on}</td>
                        <td>
                          <span className={OUTCOME_CLASS[item.outcome]}>{OUTCOME_LABEL[item.outcome]}</span>
                        </td>
                        <td>{item.evidence}</td>
                        <td>{item.file_name ?? ""}</td>
                        <td>{item.resolved_by === null ? "" : `By test ${item.resolved_by}`}</td>
                        <td>{item.tested_by}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </>
          )}

          {chosen === undefined || view === undefined ? null : (
            <form className="pane-body" onSubmit={record} aria-labelledby="control-test-title">
              <h2 id="control-test-title">Record a test of {chosen.name}</h2>
              <div className="fields">
                <label>
                  Date
                  <input placeholder="YYYY-MM-DD" autoComplete="off" value={test.testedOn} onChange={(event) => setTest({ ...test, testedOn: event.target.value })} required />
                </label>
                <label>
                  Outcome
                  <select value={test.outcome} onChange={(event) => setTest({ ...test, outcome: event.target.value as TestOutcome | "" })} required>
                    <option value="">Choose</option>
                    <option value="passed">{OUTCOME_LABEL.passed}</option>
                    <option value="failed">{OUTCOME_LABEL.failed}</option>
                  </select>
                </label>
                <label className="wide">
                  Evidence
                  <textarea value={test.evidence} onChange={(event) => setTest({ ...test, evidence: event.target.value })} rows={3} required />
                </label>
                <label className="wide">
                  Document
                  <select value={test.documentId} onChange={(event) => setTest({ ...test, documentId: event.target.value, attachmentId: "" })}>
                    <option value="">No document</option>
                    {documents.map((record) => (
                      <option key={record.document_id} value={record.document_id}>
                        {`${record.journal_code}-${record.number} · ${record.date} · ${record.narrative}`}
                      </option>
                    ))}
                  </select>
                </label>
                {test.documentId === "" ? null : (
                  <label className="wide">
                    File
                    <select value={test.attachmentId} onChange={(event) => setTest({ ...test, attachmentId: event.target.value })}>
                      <option value="">{files.length === 0 ? "No file on this document" : "No file"}</option>
                      {files.map((file) => (
                        <option key={file.attachment_id} value={file.attachment_id}>
                          {file.file_name}
                        </option>
                      ))}
                    </select>
                  </label>
                )}
              </div>
              <div className="actions">
                <button type="submit" className="primary" disabled={busy || testIncomplete}>
                  Record test for {view.month.label}
                </button>
              </div>
            </form>
          )}
        </aside>
      </div>
    </main>
  );
}
