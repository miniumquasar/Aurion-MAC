import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { BalanceKind } from "./generated/BalanceKind";
import type { DateFormatKind } from "./generated/DateFormatKind";
import type { DecimalSeparatorKind } from "./generated/DecimalSeparatorKind";
import type { ImportModeKind } from "./generated/ImportModeKind";
import type { OpeningImportRecord } from "./generated/OpeningImportRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const ROW_ERRORS: Record<string, string> = {
  ColumnMissing: "the row has fewer columns than the mapping names",
  UnknownAccount: "no account has this code",
  AccountInactive: "the account is inactive",
  AmountUnparseable: "the amount is not a number in the chosen form, or both sides are filled",
  ContactMissing: "a receivables or payables line needs a contact name",
  ContactUnknown: "no active contact has this name",
  DateUnparseable: "the due date does not read in the chosen date format",
  NotAnOpenItemAccount: "only receivables and payables accounts take a contact",
};

// The Opening balances screen: a trial balance CSV is read under the columns the person
// names and becomes one OpeningBalance document in the opening journal. Preview reads the
// file and shows the totals the kernel wrote; nothing is stored. Post stores the document,
// and only when the debits equal the credits. The screen adds no figures: every total
// shown is the kernel's own text.
export function OpeningBalanceScreen({ active, titleId }: ScreenProps) {
  const [path, setPath] = useState("");
  const [openingDate, setOpeningDate] = useState(today());
  const [narrative, setNarrative] = useState("");
  const [hasHeader, setHasHeader] = useState(true);
  const [accountColumn, setAccountColumn] = useState("1");
  const [descriptionColumn, setDescriptionColumn] = useState("2");
  const [contactColumn, setContactColumn] = useState("");
  const [referenceColumn, setReferenceColumn] = useState("");
  const [dueColumn, setDueColumn] = useState("");
  const [dateFormat, setDateFormat] = useState<DateFormatKind>("iso");
  const [decimal, setDecimal] = useState<DecimalSeparatorKind>("point");
  const [amountKind, setAmountKind] = useState<BalanceKind>("debit_credit");
  const [signedColumn, setSignedColumn] = useState("3");
  const [debitColumn, setDebitColumn] = useState("3");
  const [creditColumn, setCreditColumn] = useState("4");
  const [result, setResult] = useState<OpeningImportRecord | undefined>(undefined);
  const [resultMode, setResultMode] = useState<ImportModeKind>("preview");
  // The digest of the last preview: Post carries exactly its lines, or is refused.
  const [previewDigest, setPreviewDigest] = useState<string | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  // Post waits for the person to confirm whose books a previewed file opens (AC13).
  const [confirmed, setConfirmed] = useState(false);
  const inFlight = useRef(false);
  // One key per form state: a repeated Post of the same form returns the first receipt;
  // changing anything the person typed starts a new one.
  const commitKey = useRef(crypto.randomUUID());
  useEffect(() => {
    commitKey.current = crypto.randomUUID();
    setConfirmed(false);
    setResult(undefined);
  }, [
    path,
    openingDate,
    narrative,
    hasHeader,
    accountColumn,
    descriptionColumn,
    contactColumn,
    referenceColumn,
    dueColumn,
    dateFormat,
    decimal,
    amountKind,
    signedColumn,
    debitColumn,
    creditColumn,
  ]);

  const optional = (text: string) => (text.trim() === "" ? undefined : text.trim());

  const run = async (mode: ImportModeKind) => {
    if (inFlight.current) {
      return;
    }
    const missing =
      path.trim() === "" ||
      openingDate.trim() === "" ||
      accountColumn.trim() === "" ||
      (amountKind === "signed" ? signedColumn.trim() === "" : debitColumn.trim() === "" || creditColumn.trim() === "");
    if (missing) {
      setNotice({ kind: "refused", code: "FieldsMissing" });
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send(
        {
          command: "import_opening_balances",
          args: {
            file_path: path.trim(),
            date: openingDate.trim(),
            narrative: optional(narrative),
            mode,
            idempotency_key: commitKey.current,
            preview_digest: mode === "commit" ? previewDigest : undefined,
            mapping: {
              has_header: hasHeader,
              account_column: accountColumn.trim(),
              description_column: optional(descriptionColumn),
              contact_column: optional(contactColumn),
              reference_column: optional(referenceColumn),
              due_date_column: optional(dueColumn),
              date_format: dateFormat,
              decimal_separator: decimal,
              amount_kind: amountKind,
              signed_column: amountKind === "signed" ? signedColumn.trim() : undefined,
              debit_column: amountKind === "debit_credit" ? debitColumn.trim() : undefined,
              credit_column: amountKind === "debit_credit" ? creditColumn.trim() : undefined,
            },
          },
        },
        "opening_import",
      );
      if (!reply.ok) {
        setResult(undefined);
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setResult(reply.value);
      setResultMode(mode);
      if (mode === "preview") {
        setConfirmed(false);
        setPreviewDigest(reply.value.digest);
      }
      const value = reply.value;
      if (value.errors.length > 0) {
        setNotice({
          kind: "done",
          text: `${value.errors.length} row(s) could not be read. Nothing was stored. Fix the mapping or the file and try again.`,
        });
      } else if (mode === "preview" && value.opening_exists) {
        setNotice({ kind: "refused", code: "OpeningAlreadyPosted" });
      } else if (mode === "preview") {
        setNotice({
          kind: "done",
          text: value.balanced
            ? `Preview: ${value.lines} line(s), debits equal credits. Nothing was stored.${value.earlier_documents > 0 ? ` ${value.earlier_documents} document(s) in this book are dated before ${openingDate}; check the opening date.` : ""}`
            : `Preview: ${value.lines} line(s), the debits do not equal the credits. Post will be refused.`,
        });
      } else if (value.document !== undefined) {
        const number = `${value.document.journal_code}-${value.document.number_prefix === undefined ? "" : `${value.document.number_prefix}-`}${value.document.number}`;
        setNotice({
          kind: "done",
          text: value.document.replayed
            ? `This file was posted already as ${number}; nothing new was stored.`
            : `Posted the opening balances as ${number}.`,
        });
      }
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    if (!confirmed) {
      setNotice({ kind: "refused", code: "OpeningNotConfirmed" });
      return;
    }
    void run("commit");
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Opening balances
        </h1>
        <span className={result !== undefined && resultMode === "commit" && result.document !== undefined ? "status status-pass" : "status status-pending"}>
          {result === undefined ? "Not read" : resultMode === "preview" ? "Preview" : "Posted"}
        </span>
      </header>
      <p className="summary">
        Starts a book from a trial balance file. Columns count from 1. Preview reads the file and shows its totals; Post
        stores one opening document in the opening journal, and only when the debits equal the credits. A line on a
        receivables or payables account needs a contact name and becomes one open item. A book keeps one opening balance:
        Preview first, then confirm the business name to post.
      </p>
      <Notices notice={notice} />

      {result !== undefined && (
        <dl className="stats" aria-label="What the file holds">
          <div className="stat">
            <dt>Lines</dt>
            <dd>{result.lines}</dd>
          </div>
          <div className="stat">
            <dt>Rows with no balance, skipped</dt>
            <dd>{result.skipped_zero}</dd>
          </div>
          <div className="stat">
            <dt>Debits</dt>
            <dd>{result.debit_total ?? "–"}</dd>
          </div>
          <div className="stat">
            <dt>Credits</dt>
            <dd>{result.credit_total ?? "–"}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Balance</dt>
            <dd className="stat-words">
              {result.debit_total !== undefined && result.credit_total !== undefined
                ? result.balanced
                  ? "They balance"
                  : "They do not balance"
                : "Shown once every row can be read"}
            </dd>
          </div>
        </dl>
      )}

      <div className="workbench">
      <form className="pane" onSubmit={onSubmit} aria-labelledby="opening-title">
        <div className="pane-body">
        <h2 id="opening-title">File and columns</h2>
        <div className="fields">
          <label className="wide">
            File path
            <input id="opening-path" value={path} onChange={(event) => setPath(event.target.value)} autoComplete="off" required />
          </label>
          <label>
            Opening date
            <input id="opening-date" value={openingDate} onChange={(event) => setOpeningDate(event.target.value)} autoComplete="off" placeholder="YYYY-MM-DD" required />
          </label>
          <label>
            Narrative (optional)
            <input value={narrative} onChange={(event) => setNarrative(event.target.value)} autoComplete="off" />
          </label>
          <label className="inline">
            <input type="checkbox" checked={hasHeader} onChange={(event) => setHasHeader(event.target.checked)} />
            The first row is a header
          </label>
          <label>
            Account code column
            <input value={accountColumn} onChange={(event) => setAccountColumn(event.target.value)} inputMode="numeric" autoComplete="off" required />
          </label>
          <label>
            Description column (optional)
            <input value={descriptionColumn} onChange={(event) => setDescriptionColumn(event.target.value)} inputMode="numeric" autoComplete="off" />
          </label>
          <label>
            Contact column (optional)
            <input value={contactColumn} onChange={(event) => setContactColumn(event.target.value)} inputMode="numeric" autoComplete="off" />
          </label>
          <label>
            Reference column (optional)
            <input value={referenceColumn} onChange={(event) => setReferenceColumn(event.target.value)} inputMode="numeric" autoComplete="off" />
          </label>
          <label>
            Due date column (optional)
            <input value={dueColumn} onChange={(event) => setDueColumn(event.target.value)} inputMode="numeric" autoComplete="off" />
          </label>
          <label>
            Date format
            <select value={dateFormat} onChange={(event) => setDateFormat(event.target.value as DateFormatKind)}>
              <option value="iso">2030-02-07</option>
              <option value="day_month_year">07/02/2030 (day first)</option>
              <option value="month_day_year">02/07/2030 (month first)</option>
            </select>
          </label>
          <label>
            Amounts are in
            <select value={amountKind} onChange={(event) => setAmountKind(event.target.value as BalanceKind)}>
              <option value="debit_credit">Two columns, debit and credit</option>
              <option value="signed">One column, debit positive and credit negative</option>
            </select>
          </label>
          {amountKind === "signed" ? (
            <label>
              Amount column
              <input value={signedColumn} onChange={(event) => setSignedColumn(event.target.value)} inputMode="numeric" autoComplete="off" required />
            </label>
          ) : (
            <>
              <label>
                Debit column
                <input value={debitColumn} onChange={(event) => setDebitColumn(event.target.value)} inputMode="numeric" autoComplete="off" required />
              </label>
              <label>
                Credit column
                <input value={creditColumn} onChange={(event) => setCreditColumn(event.target.value)} inputMode="numeric" autoComplete="off" required />
              </label>
            </>
          )}
          <label>
            Decimal mark
            <select value={decimal} onChange={(event) => setDecimal(event.target.value as DecimalSeparatorKind)}>
              <option value="point">Point: 1,234.50</option>
              <option value="comma">Comma: 1.234,50</option>
            </select>
          </label>
        </div>
        </div>
        <div className="pane-foot">
          {result !== undefined && resultMode === "preview" && result.errors.length === 0 && !result.opening_exists && (
            <label className="inline">
              <input type="checkbox" checked={confirmed} onChange={(event) => setConfirmed(event.target.checked)} />
              These are the opening balances of {result.entity_name} at {openingDate}.
            </label>
          )}
          <div className="actions">
            <button type="button" onClick={() => void run("preview")} disabled={busy}>
              Preview
            </button>
            <button type="submit" className="primary" disabled={busy || !confirmed}>
              Post <kbd>Enter</kbd>
            </button>
          </div>
        </div>
      </form>

      {result === undefined ? (
        <section className="pane pane-detail" aria-label="Result">
          <p className="pane-empty">Preview the file to see its lines and totals here.</p>
        </section>
      ) : (
        <section className="pane pane-detail" aria-labelledby="opening-result-title">
          <div className="pane-body">
            <h2 id="opening-result-title">{resultMode === "preview" ? "Preview" : "Posted"}</h2>
            <p className="summary">
              Lines: {result.lines}. Rows with no balance, skipped: {result.skipped_zero}.
              {result.debit_total !== undefined && result.credit_total !== undefined
                ? ` Debits ${result.debit_total}, credits ${result.credit_total}: ${result.balanced ? "they balance" : "they do not balance"}.`
                : " Totals are shown once every row can be read."}
            </p>
          </div>
          {result.errors.length > 0 && (
            <table aria-label="Rows that could not be read">
              <thead>
                <tr>
                  <th scope="col">Row</th>
                  <th scope="col">Problem</th>
                </tr>
              </thead>
              <tbody>
                {result.errors.map((error) => (
                  <tr key={`${error.row}-${error.error}`}>
                    <th scope="row">{error.row}</th>
                    <td>
                      {error.error}: {ROW_ERRORS[error.error] ?? "the row cannot be read"}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>
      )}
      </div>
    </main>
  );
}
