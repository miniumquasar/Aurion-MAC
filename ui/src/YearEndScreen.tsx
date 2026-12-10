import { useCallback, useEffect, useRef, useState } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { ClosePreviewRecord } from "./generated/ClosePreviewRecord";
import type { FiscalYearRecord } from "./generated/FiscalYearRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The Year-end close screen: choose a fiscal year, read the closing document the
// kernel would post, then close. The close moves every profit and loss balance into
// retained earnings, and sets the lock date to the year end. A closed year is reopened
// only by reversing the close, with a reason; the Owner does that.
export function YearEndScreen({ active, titleId }: ScreenProps) {
  const [years, setYears] = useState<FiscalYearRecord[]>([]);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [yearId, setYearId] = useState("");
  const [preview, setPreview] = useState<ClosePreviewRecord | undefined>(undefined);
  const [reason, setReason] = useState("");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  // One key per intended act: a press that is repeated after a failure reuses it,
  // and a success takes a new one.
  const closeKey = useRef(crypto.randomUUID());
  const reopenKey = useRef(crypto.randomUUID());
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const list = await send({ command: "list_fiscal_years", args: {} }, "fiscal_year_list");
    if (list.ok) {
      setYears(list.value.years);
      setYearId((current) => (current === "" ? (list.value.years[0]?.fiscal_year_id ?? "") : current));
    } else {
      setNotice({ kind: "refused", code: list.code });
    }
    const listed = await send({ command: "list_accounts", args: {} }, "account_list");
    if (listed.ok) {
      setAccounts(listed.value);
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const selected = years.find((year) => year.fiscal_year_id === yearId);
  const accountName = (id: string) => {
    const account = accounts.find((entry) => entry.account_id === id);
    return account === undefined ? id : `${account.code} ${account.name}`;
  };

  const once = async (work: () => Promise<void>) => {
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

  const build = () =>
    once(async () => {
      const reply = await send(
        { command: "build_year_end_close", args: { fiscal_year_id: yearId } },
        "close_preview",
      );
      if (!reply.ok) {
        setPreview(undefined);
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      setPreview(reply.value);
      setNotice({ kind: "done", text: `The close of ${selected?.start ?? ""} to ${selected?.end ?? ""} is shown below. Nothing is posted yet.` });
    });

  const close = () =>
    once(async () => {
      const reply = await send(
        { command: "close_year", args: { fiscal_year_id: yearId, idempotency_key: closeKey.current } },
        "commit_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      closeKey.current = crypto.randomUUID();
      setPreview(undefined);
      setNotice({ kind: "done", text: `Closed the year: ${reply.value.journal_code} ${reply.value.number}. The lock date is the year end.` });
      await reload();
    });

  const reopen = () =>
    once(async () => {
      const reply = await send(
        {
          command: "reopen_year",
          args: { fiscal_year_id: yearId, reason, idempotency_key: reopenKey.current },
        },
        "commit_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      reopenKey.current = crypto.randomUUID();
      setReason("");
      setPreview(undefined);
      setNotice({ kind: "done", text: `Reopened the year by reversal: ${reply.value.journal_code} ${reply.value.number}.` });
      await reload();
    });

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Year-end close
        </h1>
        {years.length === 0 ? null : (
          <label className="page-head-field">
            <span className="visually-hidden">Year</span>
            <select
              id="close-year"
              value={yearId}
              onChange={(event) => {
                setYearId(event.target.value);
                setPreview(undefined);
              }}
            >
              {years.map((year) => (
                <option key={year.fiscal_year_id} value={year.fiscal_year_id}>
                  {year.start} to {year.end}
                  {year.closed ? " (closed)" : ""}
                </option>
              ))}
            </select>
          </label>
        )}
        {selected === undefined ? null : (
          <span className={selected.closed ? "status status-pass" : "status status-pending"}>{selected.closed ? "Closed" : "Open"}</span>
        )}
      </header>
      <p className="summary">
        The close posts one document that moves every profit and loss balance of the year into the retained
        earnings account and sets the lock date to the year end. Read it first; nothing is posted until you close.
      </p>
      <Notices notice={notice} />

      {years.length === 0 ? (
        <p className="summary">There is no fiscal year. Create one on the Periods and lock screen.</p>
      ) : (
        <div className="workbench">
          <section className="pane" aria-labelledby="close-lines-title">
            <div className="pane-body">
              <h2 id="close-lines-title">
                {preview === undefined ? (
                  "The closing document"
                ) : (
                  <>
                    The closing document, dated {preview.date}
                    {preview.adjustment ? " (adjustment period)" : ""} <span className="count">{preview.lines.length}</span>
                  </>
                )}
              </h2>
              {preview === undefined ? (
                <p className="pane-empty">Choose Show the close to read the document before anything is posted.</p>
              ) : (
                <p className="summary">{preview.narrative}</p>
              )}
            </div>
            {preview === undefined ? null : (
              <table aria-labelledby="close-lines-title">
                <thead>
                  <tr>
                    <th scope="col">Account</th>
                    <th scope="col">Debit or credit</th>
                  </tr>
                </thead>
                <tbody>
                  {preview.lines.map((line) => (
                    <tr key={line.account_id}>
                      <th scope="row">{accountName(line.account_id)}</th>
                      <td>{line.amount}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </section>

          <aside className="pane pane-detail" aria-label="Close or reopen the year">
            <div className="pane-body" role="group" aria-labelledby="close-form-title">
              <h2 id="close-form-title">Fiscal year</h2>
              {selected === undefined ? null : (
                <dl className="facts">
                  <dt>First day</dt>
                  <dd>{selected.start}</dd>
                  <dt>Last day</dt>
                  <dd>{selected.end}</dd>
                </dl>
              )}
              <div className="actions">
                <button type="button" onClick={() => void build()} disabled={busy || yearId === ""}>
                  Show the close
                </button>
                <button type="button" className="primary" onClick={() => void close()} disabled={busy || preview === undefined}>
                  Close the year
                </button>
              </div>
            </div>

            {selected?.closed === true ? (
              <div className="pane-foot" role="group" aria-labelledby="reopen-title">
                <h2 id="reopen-title">Reopen this year</h2>
                <p className="summary">
                  The close is reversed, not deleted, and the lock date goes to the day before the year end. Only the
                  Owner may do this, and only when the policy allows it.
                </p>
                <div className="fields">
                  <label>
                    Reason
                    <input value={reason} onChange={(event) => setReason(event.target.value)} autoComplete="off" />
                  </label>
                </div>
                <div className="actions">
                  <button type="button" onClick={() => void reopen()} disabled={busy}>
                    Reopen the year
                  </button>
                </div>
              </div>
            ) : null}
          </aside>
        </div>
      )}
    </main>
  );
}
