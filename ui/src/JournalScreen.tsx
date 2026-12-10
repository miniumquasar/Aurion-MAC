import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { CommitReceiptRecord } from "./generated/CommitReceiptRecord";
import type { DocumentRecord } from "./generated/DocumentRecord";
import { colourText } from "./colours";
import type { DraftRecord } from "./generated/DraftRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// A line of the grid. `key` only identifies the row for React and for
// focus; it never leaves the screen.
type Line = { key: string; account_id: string; debit: string; credit: string; narrative: string };

type Entry = {
  draftId: string | undefined;
  date: string;
  narrative: string;
  adjustment: boolean;
  lines: Line[];
  // One key per entry form (D-149): a repeated send of the same form
  // reuses it, so a post that already went through is replayed, not
  // posted twice.
  idempotencyKey: string;
};

type Reversing = { documentId: string; date: string; idempotencyKey: string };

function blankLine(): Line {
  return { key: crypto.randomUUID(), account_id: "", debit: "", credit: "", narrative: "" };
}

function isBlank(line: Line): boolean {
  return line.account_id === "" && line.debit === "" && line.credit === "" && line.narrative === "";
}

function freshEntry(): Entry {
  return {
    draftId: undefined,
    date: today(),
    narrative: "",
    adjustment: false,
    lines: [blankLine(), blankLine()],
    idempotencyKey: crypto.randomUUID(),
  };
}

function entryOf(draft: DraftRecord): Entry {
  return {
    draftId: draft.draft_id,
    date: draft.date,
    narrative: draft.narrative,
    adjustment: draft.adjustment,
    lines: draft.lines.map((line) => ({ key: crypto.randomUUID(), ...line })),
    idempotencyKey: crypto.randomUUID(),
  };
}

function documentName(document: DocumentRecord): string {
  return `${document.journal_code} ${document.number}`;
}

function receiptName(receipt: CommitReceiptRecord): string {
  return `${receipt.journal_code} ${receipt.number}`;
}

// The Journal entry screen: the entry form, the unposted drafts and the
// posted documents with their reversals.
export function JournalScreen({ active, titleId }: ScreenProps) {
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [drafts, setDrafts] = useState<DraftRecord[]>([]);
  const [documents, setDocuments] = useState<DocumentRecord[]>([]);
  const [entry, setEntry] = useState<Entry>(freshEntry);
  const [reversing, setReversing] = useState<Reversing | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  // The guard itself: two key presses can arrive before React renders the
  // new `busy`, which only disables the buttons.
  const inFlight = useRef(false);
  // The id of the element that takes focus after the next render.
  const focusTarget = useRef<string | undefined>(undefined);

  // The key of the form on screen as last rendered, read after an await.
  const openKey = useRef(entry.idempotencyKey);
  openKey.current = entry.idempotencyKey;

  const begin = (): boolean => {
    if (inFlight.current) {
      return false;
    }
    inFlight.current = true;
    setBusy(true);
    return true;
  };

  const end = () => {
    inFlight.current = false;
    setBusy(false);
  };

  const refuse = (code: string) => setNotice({ kind: "refused", code });

  const reload = useCallback(async () => {
    const [accountReply, draftReply, documentReply] = await Promise.all([
      send({ command: "list_accounts", args: {} }, "account_list"),
      send({ command: "list_manual_journal_drafts", args: {} }, "draft_list"),
      send({ command: "list_documents", args: {} }, "document_list"),
    ]);
    for (const reply of [accountReply, draftReply, documentReply]) {
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
      }
    }
    if (accountReply.ok) {
      setAccounts(accountReply.value);
    }
    if (draftReply.ok) {
      setDrafts(draftReply.value);
    }
    if (documentReply.ok) {
      setDocuments(documentReply.value);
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

  const edit = (changes: Partial<Entry>) => setEntry((current) => ({ ...current, ...changes }));

  const editLine = (key: string, changes: Partial<Line>) =>
    setEntry((current) => ({
      ...current,
      lines: current.lines.map((line) => (line.key === key ? { ...line, ...changes } : line)),
    }));

  const addLine = () => {
    const line = blankLine();
    focusTarget.current = `line-account-${line.key}`;
    setEntry((current) => ({ ...current, lines: [...current.lines, line] }));
  };

  // Removes the line at `index`. Focus goes to the line that takes its
  // place, or to the one before it when it was the last, or to the Date
  // field when no line is left: never to the page body, where the
  // screen's shortcuts would no longer reach `main`.
  const removeLine = (index: number) => {
    const removed = entry.lines[index];
    if (removed === undefined) {
      return;
    }
    const neighbour = entry.lines[index + 1] ?? entry.lines[index - 1];
    focusTarget.current = neighbour === undefined ? "journal-date" : `line-account-${neighbour.key}`;
    setEntry((current) => ({ ...current, lines: current.lines.filter((line) => line.key !== removed.key) }));
  };

  const startNew = () => {
    setEntry(freshEntry());
    document.getElementById("journal-date")?.focus();
  };

  // Saves the form as a draft and returns its id, or the code with which
  // the kernel refused it.
  const saveDraft = async (): Promise<{ draftId: string } | { code: string }> => {
    // The form's key names the form that was sent: by the time the reply
    // arrives, Ctrl+N or an opened draft may have replaced it.
    const sentKey = entry.idempotencyKey;
    const reply = await send(
      {
        command: "save_manual_journal_draft",
        args: {
          draft_id: entry.draftId,
          date: entry.date,
          narrative: entry.narrative,
          adjustment: entry.adjustment,
          // A line left wholly blank is not part of the journal: the form
          // opens with spare lines, and they are not sent.
          lines: entry.lines
            .filter((line) => !isBlank(line))
            .map(({ account_id, debit, credit, narrative }) => ({
              account_id,
              debit,
              credit,
              narrative,
            })),
        },
      },
      "draft_receipt",
    );
    if (!reply.ok) {
      return { code: reply.code };
    }
    const draftId = reply.value.draft_id;
    setEntry((current) => (current.idempotencyKey === sentKey ? { ...current, draftId } : current));
    return { draftId };
  };

  const keep = async () => {
    if (!begin()) {
      return;
    }
    const saved = await saveDraft();
    end();
    if ("code" in saved) {
      refuse(saved.code);
      return;
    }
    setNotice({ kind: "done", text: `Saved draft ${saved.draftId}.` });
    await reload();
  };

  const post = async () => {
    if (!begin()) {
      return;
    }
    const sentKey = entry.idempotencyKey;
    const saved = await saveDraft();
    // A draft that is already posted may be this very form, sent before
    // its reply arrived: posting again with the same key replays it.
    const draftId = "draftId" in saved ? saved.draftId : saved.code === "NotADraft" ? entry.draftId : undefined;
    if (draftId === undefined) {
      end();
      refuse("code" in saved ? saved.code : "ShapeInvalid");
      return;
    }
    const reply = await send(
      {
        command: "post_manual_journal",
        args: { draft_id: draftId, idempotency_key: sentKey },
      },
      "commit_receipt",
    );
    end();
    if (!reply.ok) {
      refuse(reply.code);
      return;
    }
    const replayed = reply.value.replayed ? " It had already been posted by an earlier send." : "";
    setNotice({ kind: "done", text: `Posted ${receiptName(reply.value)}.${replayed}` });
    // Only the posted form is cleared; a form opened meanwhile is kept.
    const stillOpen = openKey.current === sentKey;
    if (stillOpen) {
      setEntry(freshEntry());
    }
    await reload();
    if (stillOpen) {
      document.getElementById("journal-date")?.focus();
    }
  };

  const openDraft = (draft: DraftRecord) => {
    setEntry(entryOf(draft));
    setNotice({ kind: "done", text: `Opened draft ${draft.draft_id}.` });
    document.getElementById("journal-date")?.focus();
  };

  const startReverse = (document: DocumentRecord) => {
    setReversing({ documentId: document.document_id, date: "", idempotencyKey: crypto.randomUUID() });
  };

  const confirmReverse = async () => {
    if (reversing === undefined || !begin()) {
      return;
    }
    const reply = await send(
      {
        command: "reverse_manual_journal",
        args: {
          document_id: reversing.documentId,
          date: reversing.date === "" ? undefined : reversing.date,
          idempotency_key: reversing.idempotencyKey,
        },
      },
      "commit_receipt",
    );
    end();
    if (!reply.ok) {
      refuse(reply.code);
      return;
    }
    const original = documents.find((document) => document.document_id === reversing.documentId);
    const name = original === undefined ? "the journal" : documentName(original);
    setNotice({ kind: "done", text: `Reversed ${name} with ${receiptName(reply.value)}.` });
    setReversing(undefined);
    await reload();
    // The reversal form is gone: focus returns to the row it belonged to,
    // so that the next key press starts from there.
    document.getElementById(`document-${reversing.documentId}`)?.focus();
  };

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void keep();
  };

  const onScreenKeyDown = (event: KeyboardEvent) => {
    if (!(event.ctrlKey || event.metaKey)) {
      return;
    }
    const key = event.key === "Enter" ? "enter" : event.key.toLowerCase();
    if (key !== "s" && key !== "enter" && key !== "n") {
      return;
    }
    event.preventDefault();
    // A held key repeats; each shortcut acts once per press.
    if (event.repeat) {
      return;
    }
    if (key === "s") {
      void keep();
    } else if (key === "enter") {
      void post();
    } else {
      startNew();
    }
  };

  const activeAccounts = accounts.filter((account) => account.active);
  const byId = new Map<string, AccountRecord>(accounts.map((account) => [account.account_id, account]));
  const byDocument = new Map<string, DocumentRecord>(documents.map((posted) => [posted.document_id, posted]));
  const lastKey = entry.lines.at(-1)?.key;

  const accountLabel = (accountId: string) => {
    const account = byId.get(accountId);
    return account === undefined ? accountId : `${account.code} ${account.name}`;
  };

  return (
    <main className="screen screen-wide" hidden={!active} onKeyDown={onScreenKeyDown}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Journal entry
        </h1>
        <span className="status status-pending">{entry.draftId === undefined ? "Not saved" : "Draft"}</span>
      </header>
      <p className="summary">
        Ctrl+S keeps the journal as a draft. Ctrl+Enter saves and posts it. Ctrl+N starts a new journal. Enter in the
        last field of the last line adds a line; Ctrl+Backspace in a line removes it. A line left blank is not sent.
        On macOS, Option+Tab also stops at checkboxes and buttons.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
      <form id="journal-form" className="pane" onSubmit={onSubmit} aria-labelledby="entry-title">
        <div className="pane-body">
        <h2 id="entry-title">{entry.draftId === undefined ? "New journal" : `Draft ${entry.draftId}`}</h2>
        <div className="fields">
          <label>
            Date
            <input
              id="journal-date"
              value={entry.date}
              onChange={(event) => edit({ date: event.target.value })}
              placeholder="YYYY-MM-DD"
              autoComplete="off"
              inputMode="numeric"
            />
          </label>
          <label className="wide">
            Narrative
            <input value={entry.narrative} onChange={(event) => edit({ narrative: event.target.value })} autoComplete="off" />
          </label>
          <label className="inline">
            <input type="checkbox" checked={entry.adjustment} onChange={(event) => edit({ adjustment: event.target.checked })} />
            Adjustment period
          </label>
        </div>
        </div>

        <table className="grid" aria-label="Journal lines">
          <thead>
            <tr>
              <th scope="col">Account</th>
              <th scope="col" className="amount">
                Debit
              </th>
              <th scope="col" className="amount">
                Credit
              </th>
              <th scope="col">Line narrative</th>
              <th scope="col">
                <span className="visually-hidden">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {entry.lines.map((line, index) => {
              const position = `line ${index + 1}`;
              const inactive = line.account_id !== "" && !activeAccounts.some((account) => account.account_id === line.account_id);
              return (
                <tr
                  key={line.key}
                  onKeyDown={(event) => {
                    if ((event.ctrlKey || event.metaKey) && event.key === "Backspace") {
                      event.preventDefault();
                      if (!event.repeat) {
                        removeLine(index);
                      }
                    }
                  }}
                >
                  <td>
                    <select
                      id={`line-account-${line.key}`}
                      aria-label={`Account, ${position}`}
                      value={line.account_id}
                      onChange={(event) => editLine(line.key, { account_id: event.target.value })}
                    >
                      <option value="">Choose an account</option>
                      {activeAccounts.map((account) => (
                        <option key={account.account_id} value={account.account_id}>
                          {account.code} {account.name}
                        </option>
                      ))}
                      {inactive && <option value={line.account_id}>{accountLabel(line.account_id)} (inactive)</option>}
                    </select>
                  </td>
                  <td>
                    <input
                      className="amount"
                      aria-label={`Debit, ${position}`}
                      value={line.debit}
                      onChange={(event) => editLine(line.key, { debit: event.target.value })}
                      inputMode="decimal"
                      autoComplete="off"
                    />
                  </td>
                  <td>
                    <input
                      className="amount"
                      aria-label={`Credit, ${position}`}
                      value={line.credit}
                      onChange={(event) => editLine(line.key, { credit: event.target.value })}
                      inputMode="decimal"
                      autoComplete="off"
                    />
                  </td>
                  <td>
                    <input
                      aria-label={`Line narrative, ${position}`}
                      value={line.narrative}
                      onChange={(event) => editLine(line.key, { narrative: event.target.value })}
                      autoComplete="off"
                      onKeyDown={(event) => {
                        const plain = !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey;
                        if (event.key === "Enter" && plain && line.key === lastKey) {
                          event.preventDefault();
                          addLine();
                        }
                      }}
                    />
                  </td>
                  <td>
                    <button type="button" onClick={() => removeLine(index)} aria-label={`Remove ${position}`}>
                      Remove
                    </button>
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>

        <div className="pane-foot">
          <button type="button" onClick={addLine}>
            Add line
          </button>
        </div>
      </form>

      <aside className="pane pane-detail" aria-label="Drafts and posting">
      <div className="pane-body">
        <h2 id="drafts-title">
          Drafts <span className="count">{drafts.length}</span>
        </h2>
        {drafts.length === 0 ? <p className="pane-empty">No unposted drafts.</p> : null}
      </div>
      {drafts.length === 0 ? null : (
        <table aria-labelledby="drafts-title">
          <thead>
            <tr>
              <th scope="col">Draft</th>
              <th scope="col">Date</th>
              <th scope="col">Narrative</th>
              <th scope="col">Lines</th>
            </tr>
          </thead>
          <tbody>
            {drafts.map((draft) => (
              <tr
                key={draft.draft_id}
                tabIndex={0}
                className={draft.draft_id === entry.draftId ? "row-action row-current" : "row-action"}
                onClick={() => openDraft(draft)}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    openDraft(draft);
                  }
                }}
              >
                <th scope="row">{draft.draft_id}</th>
                <td>{draft.date}</td>
                <td>{draft.narrative}</td>
                <td>{draft.lines.length}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      <div className="pane-foot">
        <div className="actions">
          <button type="submit" form="journal-form" disabled={busy}>
            Keep as draft <kbd>Ctrl+S</kbd>
          </button>
          <button type="button" className="primary" disabled={busy} onClick={() => void post()}>
            Post <kbd>Ctrl+Enter</kbd>
          </button>
          <button type="button" onClick={startNew}>
            New journal <kbd>Ctrl+N</kbd>
          </button>
        </div>
      </div>
      </aside>
      </div>

      <h2 id="documents-title">
        Posted journals <span className="count">{documents.length}</span>
      </h2>
      <p className="summary">R on a focused row, or its Reverse button, opens the reversal form.</p>
      <section className="pane" aria-labelledby="documents-title">
      {documents.length === 0 ? (
        <p className="pane-empty">Nothing is posted yet.</p>
      ) : (
        <table aria-labelledby="documents-title">
          <thead>
            <tr>
              <th scope="col">Journal</th>
              <th scope="col">Date</th>
              <th scope="col">Narrative</th>
              <th scope="col">Reversal</th>
              <th scope="col">
                <span className="visually-hidden">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {documents.map((document) => {
              const reversible = !document.reversal && document.reversed_by === undefined;
              const reverses = document.reverses_document_id === undefined ? undefined : byDocument.get(document.reverses_document_id);
              const reversedBy = document.reversed_by === undefined ? undefined : byDocument.get(document.reversed_by);
              const open = reversing?.documentId === document.document_id;
              return (
                <DocumentRows
                  key={document.document_id}
                  document={document}
                  marks={[
                    colourText(document.colour),
                    document.reversal ? `reversal of ${reverses === undefined ? "a journal" : documentName(reverses)}` : "",
                    document.reversed_by === undefined
                      ? ""
                      : `reversed by ${reversedBy === undefined ? "a journal" : documentName(reversedBy)}`,
                  ]
                    .filter((mark) => mark !== "")
                    .join("; ")}
                  reversible={reversible}
                  reversing={open ? reversing : undefined}
                  busy={busy}
                  onReverse={() => startReverse(document)}
                  onDate={(date) => setReversing((current) => (current === undefined ? current : { ...current, date }))}
                  onConfirm={() => void confirmReverse()}
                  onCancel={() => {
                    setReversing(undefined);
                    window.document.getElementById(`document-${document.document_id}`)?.focus();
                  }}
                />
              );
            })}
          </tbody>
        </table>
      )}
      </section>
    </main>
  );
}

type DocumentRowsProps = {
  document: DocumentRecord;
  marks: string;
  reversible: boolean;
  reversing: Reversing | undefined;
  busy: boolean;
  onReverse: () => void;
  onDate: (date: string) => void;
  onConfirm: () => void;
  onCancel: () => void;
};

// One posted document, and below it the inline reversal form while it is
// open.
function DocumentRows({ document, marks, reversible, reversing, busy, onReverse, onDate, onConfirm, onCancel }: DocumentRowsProps) {
  const name = documentName(document);
  const dateId = `reverse-date-${document.document_id}`;
  const open = reversing !== undefined;

  // Focus moves once, when the form opens, not on every keystroke.
  useEffect(() => {
    if (open) {
      window.document.getElementById(dateId)?.focus();
    }
  }, [open, dateId]);

  return (
    <>
      <tr
        id={`document-${document.document_id}`}
        tabIndex={0}
        className="row-action"
        onKeyDown={(event) => {
          const plain = !event.ctrlKey && !event.metaKey && !event.altKey;
          if (plain && event.target === event.currentTarget && event.key.toLowerCase() === "r" && reversible) {
            event.preventDefault();
            onReverse();
          }
        }}
      >
        <th scope="row">{name}</th>
        <td>{document.date}</td>
        <td>{document.narrative}</td>
        <td>{marks}</td>
        <td>
          {reversible && (
            <button type="button" onClick={onReverse} aria-label={`Reverse ${name}`}>
              Reverse
            </button>
          )}
        </td>
      </tr>
      {reversing !== undefined && (
        <tr className="inline-form">
          <td colSpan={5}>
            <div
              role="group"
              aria-label={`Reverse ${name}`}
              onKeyDown={(event) => {
                if (event.key === "Escape") {
                  event.preventDefault();
                  onCancel();
                } else if (event.key === "Enter" && event.target instanceof HTMLInputElement) {
                  event.preventDefault();
                  onConfirm();
                }
              }}
            >
              <label>
                Reversal date (empty for the date of {name})
                <input
                  id={dateId}
                  value={reversing.date}
                  onChange={(event) => onDate(event.target.value)}
                  placeholder="YYYY-MM-DD"
                  autoComplete="off"
                  inputMode="numeric"
                />
              </label>
              <button type="button" className="primary" disabled={busy} onClick={onConfirm}>
                Confirm reversal
              </button>
              <button type="button" onClick={onCancel}>
                Cancel
              </button>
            </div>
          </td>
        </tr>
      )}
    </>
  );
}
