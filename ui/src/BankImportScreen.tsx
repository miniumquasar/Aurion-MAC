import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { AmountKind } from "./generated/AmountKind";
import type { BankLineRecord } from "./generated/BankLineRecord";
import type { DateFormatKind } from "./generated/DateFormatKind";
import type { DecimalSeparatorKind } from "./generated/DecimalSeparatorKind";
import type { ImportModeKind } from "./generated/ImportModeKind";
import type { ImportResultRecord } from "./generated/ImportResultRecord";
import type { SignKind } from "./generated/SignKind";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const ROW_ERRORS: Record<string, string> = {
  DateUnparseable: "the date does not read in the chosen date format",
  AmountUnparseable: "the amount is not a number in the chosen form",
  ColumnMissing: "the row has fewer columns than the mapping names",
};

// The Bank import screen: a bank CSV is read under the columns, date format and
// decimal separator the person declares; nothing is guessed. Preview lists every
// row error and stores nothing. Import stores the new lines; a line already
// stored is a duplicate, so the same file can be imported again with no effect.
// The stored lines are listed below, with whether a match covers them.
export function BankImportScreen({ active, titleId }: ScreenProps) {
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [bankId, setBankId] = useState("");
  const [path, setPath] = useState("");
  const [format, setFormat] = useState<"csv" | "ofx" | "qif" | "camt053">("csv");
  const [hasHeader, setHasHeader] = useState(true);
  const [dateColumn, setDateColumn] = useState("1");
  const [dateFormat, setDateFormat] = useState<DateFormatKind>("iso");
  const [descriptionColumn, setDescriptionColumn] = useState("2");
  const [referenceColumn, setReferenceColumn] = useState("");
  const [balanceColumn, setBalanceColumn] = useState("");
  const [decimal, setDecimal] = useState<DecimalSeparatorKind>("point");
  const [amountKind, setAmountKind] = useState<AmountKind>("signed");
  const [amountColumn, setAmountColumn] = useState("3");
  const [sign, setSign] = useState<SignKind>("positive_is_money_in");
  const [moneyIn, setMoneyIn] = useState("3");
  const [moneyOut, setMoneyOut] = useState("4");
  const [declaredRows, setDeclaredRows] = useState("");
  const [declaredIn, setDeclaredIn] = useState("");
  const [declaredOut, setDeclaredOut] = useState("");
  // The digest of the last preview: Import stores exactly what it showed, or is refused.
  const [previewDigest, setPreviewDigest] = useState<string | undefined>(undefined);
  const [result, setResult] = useState<ImportResultRecord | undefined>(undefined);
  const [resultMode, setResultMode] = useState<ImportModeKind>("preview");
  const [lines, setLines] = useState<BankLineRecord[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Which list is on screen. Until a tab is picked, rows that could not be read come first.
  const [tab, setTab] = useState<"lines" | "unread" | undefined>(undefined);
  const unread = result?.errors ?? [];
  const shownTab = tab ?? (unread.length > 0 ? "unread" : "lines");
  const matchedLines = lines.filter((line) => line.matched);

  const loadLines = useCallback(async (bank: string) => {
    if (bank === "") {
      setLines([]);
      return;
    }
    const reply = await send({ command: "list_statement_lines", args: { bank_account: bank, state: "all" } }, "statement_line_list");
    if (reply.ok) {
      setLines(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
  }, []);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_accounts", args: {} }, "account_list");
    if (reply.ok) {
      setAccounts(reply.value.filter((account) => account.active && account.flags.includes("control_bank")));
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
      void loadLines(bankId);
    }
    // The lines are read when the screen is opened and when the account changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, reload]);

  const chooseBank = (id: string) => {
    setBankId(id);
    setResult(undefined);
    void loadLines(id);
  };

  const run = async (mode: ImportModeKind) => {
    if (inFlight.current) {
      return;
    }
    const reference = referenceColumn.trim() === "" ? undefined : referenceColumn.trim();
    const missing =
      dateColumn.trim() === "" ||
      descriptionColumn.trim() === "" ||
      (amountKind === "signed" ? amountColumn.trim() === "" : moneyIn.trim() === "" || moneyOut.trim() === "");
    const declaring = [declaredRows, declaredIn, declaredOut].some((value) => value.trim() !== "");
    const declaredMissing = declaring && [declaredRows, declaredIn, declaredOut].some((value) => value.trim() === "");
    if (missing || declaredMissing || bankId === "" || path.trim() === "") {
      setNotice({ kind: "refused", code: "FieldsMissing" });
      return;
    }
    if (mode === "commit" && previewDigest === undefined) {
      setNotice({ kind: "refused", code: "ImportPreviewFirst" });
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send(
        {
          command: "import_bank_csv",
          args: {
            file_path: path.trim(),
            bank_account: bankId,
            mode,
            format,
            declared: declaring ? { rows: declaredRows, money_in: declaredIn, money_out: declaredOut } : undefined,
            preview_digest: mode === "commit" ? previewDigest : undefined,
            mapping: {
              has_header: hasHeader,
              date_column: dateColumn.trim(),
              date_format: dateFormat,
              description_column: descriptionColumn.trim(),
              reference_column: reference,
              balance_column: balanceColumn.trim() === "" ? undefined : balanceColumn.trim(),
              decimal_separator: decimal,
              amount_kind: amountKind,
              signed_column: amountKind === "signed" ? amountColumn.trim() : undefined,
              sign: amountKind === "signed" ? sign : undefined,
              money_in_column: amountKind === "in_out" ? moneyIn.trim() : undefined,
              money_out_column: amountKind === "in_out" ? moneyOut.trim() : undefined,
            },
          },
        },
        "import_result",
      );
      if (!reply.ok) {
        setResult(undefined);
        setPreviewDigest(undefined);
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setResult(reply.value);
      setResultMode(mode);
      setPreviewDigest(mode === "preview" && reply.value.errors.length === 0 ? reply.value.digest : undefined);
      if (reply.value.errors.length > 0) {
        setNotice({
          kind: "done",
          text: `${reply.value.errors.length} row(s) could not be read. Nothing was stored. Fix the mapping or the file and try again.`,
        });
      } else if (mode === "preview") {
        setNotice({
          kind: "done",
          text: `Preview: ${reply.value.new} new line(s), ${reply.value.duplicates} already stored. Nothing was stored.`,
        });
      } else {
        setNotice({
          kind: "done",
          text: `Imported ${reply.value.new} new line(s); ${reply.value.duplicates} were already stored.`,
        });
        await loadLines(bankId);
      }
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void run("commit");
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Bank import
        </h1>
        <label className="page-head-field">
          <span className="visually-hidden">Bank account</span>
          <select id="import-bank" form="import-form" value={bankId} onChange={(event) => chooseBank(event.target.value)} required>
            <option value="">Choose a bank account</option>
            {accounts.map((account) => (
              <option key={account.account_id} value={account.account_id}>
                {account.code} {account.name}
              </option>
            ))}
          </select>
        </label>
        <span className={result !== undefined && resultMode === "commit" && unread.length === 0 ? "status status-pass" : "status status-pending"}>
          {result === undefined ? "Nothing read yet" : unread.length > 0 ? "Nothing stored" : resultMode === "preview" ? "Preview" : "Imported"}
        </span>
      </header>
      <p className="summary">
        Reads a bank CSV file under the columns you name. Columns count from 1. Preview shows what would be stored and
        every row it cannot read; Import stores exactly the new lines of that preview, and is refused if the file or its
        columns changed since. Give the statement's row count and totals to check the file
        is complete; Import is refused while they differ, and without them completeness is reported as unverified. A line already stored is skipped, so importing the same file
        again changes nothing. A stored line is never edited.
      </p>
      <Notices notice={notice} />

      <dl className="stats" aria-label="What the file holds and what is stored">
        <div className="stat stat-key">
          <dt>New lines{result === undefined ? "" : resultMode === "preview" ? " in the preview" : " imported"}</dt>
          <dd>{result?.new ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Already stored</dt>
          <dd>{result?.duplicates ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Rows not read</dt>
          <dd>{result === undefined ? "–" : unread.length}</dd>
        </div>
        <div className="stat">
          <dt>Stored lines</dt>
          <dd className="stat-words">
            {matchedLines.length} matched, {lines.length} in all
          </dd>
        </div>
      </dl>
      {result?.controls.map((line) => (
        <p key={line} className="summary">
          {line}
        </p>
      ))}

      <div className="workbench">
        <section className="pane" aria-labelledby="stored-lines-title">
          <div className="tabs" role="tablist" aria-label="Lines and rows">
            <button type="button" role="tab" className="tab" aria-selected={shownTab === "lines"} onClick={() => setTab("lines")}>
              Stored lines <span className="count">{lines.length}</span>
            </button>
            <button type="button" role="tab" className="tab" aria-selected={shownTab === "unread"} onClick={() => setTab("unread")}>
              Rows not read <span className="count">{unread.length}</span>
            </button>
          </div>
          <h2 id="stored-lines-title" className="visually-hidden">
            {shownTab === "lines" ? "Stored lines" : "Rows that could not be read"}
          </h2>
          {shownTab === "unread" ? (
            unread.length === 0 ? (
              <p className="pane-empty">{result === undefined ? "Preview or import a file first." : "Every row was read."}</p>
            ) : (
              <table aria-label="Rows that could not be read">
                <thead>
                  <tr>
                    <th scope="col">Row</th>
                    <th scope="col">Problem</th>
                  </tr>
                </thead>
                <tbody>
                  {unread.map((error) => (
                    <tr key={`${error.row}-${error.error}`}>
                      <th scope="row">{error.row}</th>
                      <td>
                        {error.error}: {ROW_ERRORS[error.error] ?? "the row cannot be read"}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )
          ) : lines.length === 0 ? (
            <p className="pane-empty">{bankId === "" ? "Choose a bank account." : "No line is stored for this account."}</p>
          ) : (
            <table aria-labelledby="stored-lines-title">
              <thead>
                <tr>
                  <th scope="col">Date</th>
                  <th scope="col">Description</th>
                  <th scope="col">Reference</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col">Same line no.</th>
                  <th scope="col">Matched</th>
                </tr>
              </thead>
              <tbody>
                {lines.map((line) => (
                  <tr key={line.line_id}>
                    <td>{line.date}</td>
                    <td className="narrative">{line.description}</td>
                    <td>{line.reference ?? ""}</td>
                    <td className="amount">{line.amount}</td>
                    <td>{line.occurrence + 1}</td>
                    <td>{line.matched ? "Yes" : "No"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

      <form id="import-form" className="pane pane-detail" onSubmit={onSubmit} aria-labelledby="import-title">
        <div className="pane-body">
        <h2 id="import-title">File and columns</h2>
        <div className="fields">
          <label className="wide">
            File path
            <input id="import-path" value={path} onChange={(event) => setPath(event.target.value)} autoComplete="off" required />
          </label>
          <label>
            File format
            <select value={format} onChange={(event) => setFormat(event.target.value === "ofx" || event.target.value === "qif" || event.target.value === "camt053" ? event.target.value : "csv")}>
              <option value="csv">CSV, read under the columns below</option>
              <option value="ofx">OFX or QFX, read by its own tags</option>
              <option value="qif">QIF, read by its field letters, in the date format below</option>
              <option value="camt053">CAMT.053 (ISO 20022), read by its own tags</option>
            </select>
          </label>
          <label className="inline">
            <input type="checkbox" checked={hasHeader} onChange={(event) => setHasHeader(event.target.checked)} />
            The first row is a header
          </label>
          <label>
            Date column
            <input value={dateColumn} onChange={(event) => setDateColumn(event.target.value)} inputMode="numeric" autoComplete="off" required />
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
            Description column
            <input value={descriptionColumn} onChange={(event) => setDescriptionColumn(event.target.value)} inputMode="numeric" autoComplete="off" required />
          </label>
          <label>
            Reference column (optional)
            <input value={referenceColumn} onChange={(event) => setReferenceColumn(event.target.value)} inputMode="numeric" autoComplete="off" />
          </label>
          <label>
            Running balance column (optional)
            <input value={balanceColumn} onChange={(event) => setBalanceColumn(event.target.value)} inputMode="numeric" autoComplete="off" />
          </label>
          <label>
            Amounts are in
            <select value={amountKind} onChange={(event) => setAmountKind(event.target.value as AmountKind)}>
              <option value="signed">One column, with a sign</option>
              <option value="in_out">Two columns, money in and money out</option>
            </select>
          </label>
          {amountKind === "signed" ? (
            <>
              <label>
                Amount column
                <input value={amountColumn} onChange={(event) => setAmountColumn(event.target.value)} inputMode="numeric" autoComplete="off" required />
              </label>
              <label>
                A positive number is
                <select value={sign} onChange={(event) => setSign(event.target.value as SignKind)}>
                  <option value="positive_is_money_in">Money in</option>
                  <option value="positive_is_money_out">Money out</option>
                </select>
              </label>
            </>
          ) : (
            <>
              <label>
                Money in column
                <input value={moneyIn} onChange={(event) => setMoneyIn(event.target.value)} inputMode="numeric" autoComplete="off" required />
              </label>
              <label>
                Money out column
                <input value={moneyOut} onChange={(event) => setMoneyOut(event.target.value)} inputMode="numeric" autoComplete="off" required />
              </label>
            </>
          )}
          <label>
            Rows on the statement (optional)
            <input value={declaredRows} onChange={(event) => setDeclaredRows(event.target.value)} inputMode="numeric" autoComplete="off" />
          </label>
          <label>
            Statement money in (optional)
            <input value={declaredIn} onChange={(event) => setDeclaredIn(event.target.value)} inputMode="decimal" autoComplete="off" />
          </label>
          <label>
            Statement money out (optional)
            <input value={declaredOut} onChange={(event) => setDeclaredOut(event.target.value)} inputMode="decimal" autoComplete="off" />
          </label>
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
          <div className="actions">
            <button type="button" onClick={() => void run("preview")} disabled={busy}>
              Preview
            </button>
            <button type="submit" className="primary" disabled={busy || previewDigest === undefined}>
              Import <kbd>Enter</kbd>
            </button>
          </div>
        </div>
      </form>
      </div>
    </main>
  );
}
