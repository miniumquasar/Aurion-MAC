import { useCallback, useEffect, useRef, useState } from "react";
import type { KeyboardEvent } from "react";

import type { DrillRequest, ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { DocumentRecord } from "./generated/DocumentRecord";
import { colourText } from "./colours";
import type { DrillReport } from "./generated/DrillReport";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Reversing = { date: string; idempotencyKey: string };

function documentName(document: DocumentRecord): string {
  return `${document.journal_code} ${document.number}`;
}

type PostingListProps = ScreenProps & {
  drill: DrillRequest | undefined;
  onBack: () => void;
};

// The Posting list: the postings behind a cell, a posting's journal
// document, and the reversal of that document through the S01 command. The
// screen only shows what the kernel returned.
export function PostingListScreen({ active, titleId, drill, onBack }: PostingListProps) {
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [documents, setDocuments] = useState<DocumentRecord[]>([]);
  const [report, setReport] = useState<DrillReport | undefined>(undefined);
  // The document opened from a posting, as the kernel drilled it.
  const [opened, setOpened] = useState<DrillReport | undefined>(undefined);
  const [reversing, setReversing] = useState<Reversing | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // The element that takes focus after the next render.
  const focusTarget = useRef<string | undefined>(undefined);

  const refuse = (code: string) => setNotice({ kind: "refused", code });

  const load = useCallback(async (request: DrillRequest, documentId: string | undefined) => {
    const [accountReply, documentReply, drillReply] = await Promise.all([
      send({ command: "list_accounts", args: {} }, "account_list"),
      send({ command: "list_documents", args: {} }, "document_list"),
      send({ command: "drill_down", args: { target: request.target } }, "drill"),
    ]);
    for (const reply of [accountReply, documentReply, drillReply]) {
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
      }
    }
    if (accountReply.ok) {
      setAccounts(accountReply.value);
    }
    if (documentReply.ok) {
      setDocuments(documentReply.value);
    }
    if (drillReply.ok) {
      setReport(drillReply.value);
    }
    if (documentId !== undefined) {
      const openedReply = await send(
        { command: "drill_down", args: { target: { target: "document", value: { document_id: documentId } } } },
        "drill",
      );
      if (openedReply.ok) {
        setOpened(openedReply.value);
      } else {
        refuse(openedReply.code);
      }
    }
  }, []);

  // A new cell opened from a report replaces what was shown.
  useEffect(() => {
    if (active && drill !== undefined) {
      setOpened(undefined);
      setReversing(undefined);
      setNotice(NO_NOTICE);
      void load(drill, undefined);
    }
  }, [active, drill, load]);

  useEffect(() => {
    if (focusTarget.current !== undefined) {
      document.getElementById(focusTarget.current)?.focus();
      focusTarget.current = undefined;
    }
  });

  const byAccount = new Map<string, AccountRecord>(accounts.map((account) => [account.account_id, account]));
  const byDocument = new Map<string, DocumentRecord>(documents.map((document) => [document.document_id, document]));
  const accountText = (accountId: string) => {
    const account = byAccount.get(accountId);
    return account === undefined ? accountId : `${account.code} ${account.name}`;
  };

  const openDocument = async (documentId: string) => {
    const reply = await send(
      { command: "drill_down", args: { target: { target: "document", value: { document_id: documentId } } } },
      "drill",
    );
    if (!reply.ok) {
      refuse(reply.code);
      return;
    }
    setOpened(reply.value);
    setReversing(undefined);
    setNotice(NO_NOTICE);
    focusTarget.current = "posting-document-title";
  };

  const closeDocument = (documentId: string) => {
    setOpened(undefined);
    setReversing(undefined);
    focusTarget.current = `posting-row-${documentId}`;
  };

  const confirmReverse = async (document: DocumentRecord) => {
    if (reversing === undefined || inFlight.current || drill === undefined) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    const reply = await send(
      {
        command: "reverse_manual_journal",
        args: {
          document_id: document.document_id,
          date: reversing.date === "" ? undefined : reversing.date,
          idempotency_key: reversing.idempotencyKey,
        },
      },
      "commit_receipt",
    );
    inFlight.current = false;
    setBusy(false);
    if (!reply.ok) {
      refuse(reply.code);
      return;
    }
    setNotice({
      kind: "done",
      text: `Reversed ${documentName(document)} with ${reply.value.journal_code} ${reply.value.number}.`,
    });
    setReversing(undefined);
    await load(drill, document.document_id);
    focusTarget.current = "posting-document-title";
  };

  const onScreenKeyDown = (event: KeyboardEvent) => {
    if (event.key !== "Escape" || event.defaultPrevented) {
      return;
    }
    event.preventDefault();
    if (opened !== undefined) {
      closeDocument(opened.documents[0]?.document_id ?? "");
    } else {
      onBack();
    }
  };

  const current = opened?.documents[0];

  return (
    <main className="screen screen-wide" hidden={!active} onKeyDown={onScreenKeyDown}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Posting list
        </h1>
        <button type="button" onClick={onBack}>
          Back <kbd>Esc</kbd>
        </button>
        {report !== undefined && (
          <span className="status status-pending">
            {report.postings.length} {report.postings.length === 1 ? "posting" : "postings"}
          </span>
        )}
      </header>
      <p className="summary">
        {drill === undefined ? "Open a line of a report to see its postings." : `${drill.title}.`} Enter on a posting opens its
        journal. Esc goes back.
      </p>
      <Notices notice={notice} />

      {current === undefined && report !== undefined && (
        <section className="pane" aria-label="Postings">
        <table aria-label="Postings">
          <thead>
            <tr>
              <th scope="col">Journal</th>
              <th scope="col">Date</th>
              <th scope="col">Narrative</th>
              <th scope="col">Account</th>
              <th scope="col" className="amount">
                Debit
              </th>
              <th scope="col" className="amount">
                Credit
              </th>
            </tr>
          </thead>
          <tbody>
            {report.postings.length === 0 && (
              <tr>
                <td colSpan={6}>No postings behind this line.</td>
              </tr>
            )}
            {report.postings.map((posting) => {
              const owner = byDocument.get(posting.document_id);
              return (
                <tr
                  key={`${posting.document_id}-${posting.posting_index}`}
                  id={`posting-row-${posting.document_id}`}
                  tabIndex={0}
                  className="row-action"
                  onClick={() => void openDocument(posting.document_id)}
                  onKeyDown={(event) => {
                    if (event.key === "Enter" && event.target === event.currentTarget) {
                      event.preventDefault();
                      void openDocument(posting.document_id);
                    }
                  }}
                >
                  <th scope="row">{owner === undefined ? `Document ${posting.document_id}` : documentName(owner)}</th>
                  <td>{owner?.date ?? ""}</td>
                  <td>{owner?.narrative ?? ""}</td>
                  <td>{accountText(posting.account_id)}</td>
                  <td className="amount">{posting.debit}</td>
                  <td className="amount">{posting.credit}</td>
                </tr>
              );
            })}
          </tbody>
        </table>
        </section>
      )}

      {current !== undefined && (
        <DocumentView
          document={current}
          byDocument={byDocument}
          accountText={accountText}
          reversing={reversing}
          busy={busy}
          onReverse={() => setReversing({ date: "", idempotencyKey: crypto.randomUUID() })}
          onDate={(date) => setReversing((current) => (current === undefined ? current : { ...current, date }))}
          onConfirm={() => void confirmReverse(current)}
          onCancelReverse={() => {
            setReversing(undefined);
            focusTarget.current = "posting-document-title";
          }}
          onClose={() => closeDocument(current.document_id)}
        />
      )}
    </main>
  );
}

type DocumentViewProps = {
  document: DocumentRecord;
  byDocument: Map<string, DocumentRecord>;
  accountText: (accountId: string) => string;
  reversing: Reversing | undefined;
  busy: boolean;
  onReverse: () => void;
  onDate: (date: string) => void;
  onConfirm: () => void;
  onCancelReverse: () => void;
  onClose: () => void;
};

// One journal document with its lines, its reversal links and the reversal
// form. A reversal and a reversed document cannot be reversed again.
function DocumentView({
  document,
  byDocument,
  accountText,
  reversing,
  busy,
  onReverse,
  onDate,
  onConfirm,
  onCancelReverse,
  onClose,
}: DocumentViewProps) {
  const name = documentName(document);
  const reversible = !document.reversal && document.reversed_by === undefined;
  const reverses = document.reverses_document_id === undefined ? undefined : byDocument.get(document.reverses_document_id);
  const reversedBy = document.reversed_by === undefined ? undefined : byDocument.get(document.reversed_by);
  const marks = [
    colourText(document.colour),
    document.reversal ? `reversal of ${reverses === undefined ? "a journal" : documentName(reverses)}` : "",
    document.reversed_by === undefined ? "" : `reversed by ${reversedBy === undefined ? "a journal" : documentName(reversedBy)}`,
  ]
    .filter((mark) => mark !== "")
    .join("; ");

  // Focus moves once, when the reversal form opens.
  const open = reversing !== undefined;
  useEffect(() => {
    if (open) {
      window.document.getElementById("posting-reverse-date")?.focus();
    }
  }, [open]);

  return (
    <section
      className="pane"
      aria-labelledby="posting-document-title"
      onKeyDown={(event) => {
        const plain = !event.ctrlKey && !event.metaKey && !event.altKey;
        if (plain && event.target === window.document.getElementById("posting-document-title") && event.key.toLowerCase() === "r" && reversible) {
          event.preventDefault();
          onReverse();
        }
      }}
    >
      <div className="pane-body">
        <h2 id="posting-document-title" tabIndex={-1}>
          {name}, {document.date}
        </h2>
        <p className="summary">
          {document.narrative}
          {marks === "" ? "" : ` (${marks})`}
          {reversible ? " R reverses this journal." : ""}
        </p>
      </div>
      <table aria-label={`Lines of ${name}`}>
        <thead>
          <tr>
            <th scope="col">Account</th>
            <th scope="col" className="amount">
              Debit
            </th>
            <th scope="col" className="amount">
              Credit
            </th>
            <th scope="col">Narrative</th>
          </tr>
        </thead>
        <tbody>
          {document.lines.map((line, index) => (
            <tr key={index}>
              <th scope="row">{accountText(line.account_id)}</th>
              <td className="amount">{line.debit}</td>
              <td className="amount">{line.credit}</td>
              <td>{line.narrative}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <div className="pane-foot">
      <div className="actions">
        {reversible && (
          <button type="button" onClick={onReverse} aria-label={`Reverse ${name}`}>
            Reverse <kbd>R</kbd>
          </button>
        )}
        <button type="button" onClick={onClose}>
          Back to postings <kbd>Esc</kbd>
        </button>
      </div>
      {reversing !== undefined && (
        <div
          className="panel"
          role="group"
          aria-label={`Reverse ${name}`}
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              onCancelReverse();
            } else if (event.key === "Enter" && event.target instanceof HTMLInputElement) {
              event.preventDefault();
              onConfirm();
            }
          }}
        >
          <div className="fields">
            <label>
              Reversal date (empty for the date of {name})
              <input
                id="posting-reverse-date"
                value={reversing.date}
                onChange={(event) => onDate(event.target.value)}
                placeholder="YYYY-MM-DD"
                autoComplete="off"
                inputMode="numeric"
              />
            </label>
          </div>
          <div className="actions">
            <button type="button" className="primary" disabled={busy} onClick={onConfirm}>
              Confirm reversal
            </button>
            <button type="button" onClick={onCancelReverse}>
              Cancel
            </button>
          </div>
        </div>
      )}
      </div>
    </section>
  );
}
