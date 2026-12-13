import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { BackPostingLimitKind } from "./generated/BackPostingLimitKind";
import type { FiscalYearListRecord } from "./generated/FiscalYearListRecord";
import type { LedgerPolicyRecord } from "./generated/LedgerPolicyRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The Periods and lock screen: the fiscal years, the lock date and the ledger
// policy. A year is created with its first and last day; the lock date moves
// forward by a Reviewer or the Owner and back only with a reason and the person's own
// password re-entered, and only when the policy allows it. The policy can be tightened here, never relaxed.
export function PeriodsScreen({ active, titleId }: ScreenProps) {
  const [list, setList] = useState<FiscalYearListRecord>({ years: [] });
  const [policy, setPolicy] = useState<LedgerPolicyRecord | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [start, setStart] = useState("");
  const [end, setEnd] = useState("");
  const [adjustment, setAdjustment] = useState(false);
  // "" is a plain year; the two kinds are the long-year exceptions of the pinned pack's policy.
  const [longYear, setLongYear] = useState("");
  const [lockDate, setLockDate] = useState(today());
  const [lockReason, setLockReason] = useState("");
  const [lockPassphrase, setLockPassphrase] = useState("");
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const years = await send({ command: "list_fiscal_years", args: {} }, "fiscal_year_list");
    if (years.ok) {
      setList(years.value);
    } else {
      setNotice({ kind: "refused", code: years.code });
    }
    const current = await send({ command: "ledger_policy", args: {} }, "ledger_policy");
    if (current.ok) {
      setPolicy(current.value);
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  // One command at a time: a second press while one is running does nothing.
  const once = async (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    try {
      await work();
    } finally {
      inFlight.current = false;
    }
  };

  const createYear = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send(
        {
          command: "create_fiscal_year",
          args: { start, end, adjustment_period: adjustment, long_year: longYear === "" ? null : longYear },
        },
        "created",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      setNotice({ kind: "done", text: `Created the fiscal year ${start} to ${end}.` });
      setStart("");
      setEnd("");
      setAdjustment(false);
      setLongYear("");
      await reload();
    });
  };

  const moveLock = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send(
        {
          command: "set_lock_date",
          args: {
            date: lockDate,
            reason: lockReason.trim() === "" ? undefined : lockReason,
            passphrase: lockPassphrase === "" ? undefined : lockPassphrase,
          },
        },
        "lock_receipt",
      );
      // The password is never kept after the attempt, whatever its outcome.
      setLockPassphrase("");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      setNotice({ kind: "done", text: `The lock date is now ${reply.value.new}.` });
      setLockReason("");
      await reload();
    });
  };

  const tighten = (changes: Partial<LedgerPolicyRecord>) => {
    if (policy === undefined) {
      return;
    }
    void once(async () => {
      const reply = await send(
        { command: "apply_ledger_policy", args: { policy: { ...policy, ...changes } } },
        "master_data_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      setNotice({ kind: "done", text: `The ledger policy is now version ${reply.value.version}.` });
      await reload();
    });
  };

  const limits: { value: BackPostingLimitKind; label: string }[] = [
    { value: "none", label: "No limit" },
    { value: "refused_after_following_period_ends", label: "Refused once the following period has ended" },
  ];

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Periods and lock
        </h1>
        <span className={(list.lock_date ?? "") === "" ? "status status-pending" : "status status-pass"}>
          {(list.lock_date ?? "") === "" ? "Not locked" : "Locked"}
        </span>
      </header>
      <p className="summary">
        The lock date refuses every posting on or before it. A Reviewer or the Owner moves it forward; moving it
        back opens a locked period, so it needs a reason, your own password re-entered and a policy that allows it. A
        policy can be tightened here and never relaxed.
      </p>
      <Notices notice={notice} />

      <dl className="stats" aria-label="Where the periods stand">
        <div className="stat stat-key">
          <dt>Lock date</dt>
          <dd>{list.lock_date ?? "none"}</dd>
        </div>
        <div className="stat">
          <dt>Fiscal years</dt>
          <dd className="stat-words">
            {list.years.filter((year) => !year.closed).length} open, {list.years.filter((year) => year.closed).length} closed
          </dd>
        </div>
      </dl>

      <div className="workbench">
        <section className="pane" aria-labelledby="years-title">
          <div className="pane-body">
            <h2 id="years-title">
              Fiscal years <span className="count">{list.years.length}</span>
            </h2>
            {list.years.length === 0 ? (
              <p className="pane-empty">No fiscal year yet. Until one exists, a posting is not checked against a year.</p>
            ) : null}
          </div>
          {list.years.length === 0 ? null : (
            <table aria-labelledby="years-title">
              <thead>
                <tr>
                  <th scope="col">First day</th>
                  <th scope="col">Last day</th>
                  <th scope="col">Adjustment period</th>
                  <th scope="col">Closed</th>
                </tr>
              </thead>
              <tbody>
                {list.years.map((year) => (
                  <tr key={year.fiscal_year_id}>
                    <th scope="row">{year.start}</th>
                    <td>{year.end}</td>
                    <td>{year.adjustment_period ? "Yes" : "No"}</td>
                    <td>{year.closed ? "Yes" : "No"}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The lock date, a new fiscal year and the ledger policy">
          <form className="pane-body" onSubmit={moveLock} aria-labelledby="lock-form-title">
            <h2 id="lock-form-title">Move the lock date</h2>
            <p className="summary">
              Lock date: <strong>{list.lock_date ?? "none"}</strong>
            </p>
            <div className="fields">
              <label>
                Date
                <input id="lock-date" value={lockDate} onChange={(event) => setLockDate(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Reason (needed to move it back)
                <input value={lockReason} onChange={(event) => setLockReason(event.target.value)} autoComplete="off" />
              </label>
              <label>
                Your password (needed to move it back)
                <input
                  type="password"
                  value={lockPassphrase}
                  onChange={(event) => setLockPassphrase(event.target.value)}
                  autoComplete="current-password"
                />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Move lock date
              </button>
            </div>
          </form>

          <form className="pane-foot" onSubmit={createYear} aria-labelledby="year-form-title">
            <h2 id="year-form-title">New fiscal year</h2>
            <div className="fields">
              <label>
                First day
                <input value={start} onChange={(event) => setStart(event.target.value)} autoComplete="off" placeholder="2030-01-01" required />
              </label>
              <label>
                Last day
                <input value={end} onChange={(event) => setEnd(event.target.value)} autoComplete="off" placeholder="2030-12-31" required />
              </label>
              <label className="inline">
                <input type="checkbox" checked={adjustment} onChange={(event) => setAdjustment(event.target.checked)} />
                Has an adjustment period
              </label>
              <label>
                Longer than the usual year
                <select id="long-year" value={longYear} onChange={(event) => setLongYear(event.target.value)}>
                  <option value="">No, a plain year</option>
                  <option value="first_year">Yes, the first year of the business</option>
                  <option value="cessation">Yes, the final year of a business that ceases</option>
                </select>
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Create fiscal year
              </button>
            </div>
          </form>

          <div className="pane-foot" role="group" aria-labelledby="policy-title">
            <h2 id="policy-title">Ledger policy</h2>
            {policy === undefined ? (
              <p className="summary">The policy could not be read.</p>
            ) : (
              <div className="fields">
                <label className="inline">
                  <input
                    type="checkbox"
                    checked={policy.year_reopen_allowed}
                    disabled={!policy.year_reopen_allowed}
                    onChange={() => tighten({ year_reopen_allowed: false })}
                  />
                  A closed year may be reopened
                </label>
                <label className="inline">
                  <input
                    type="checkbox"
                    checked={policy.adjustment_period_allowed}
                    disabled={!policy.adjustment_period_allowed}
                    onChange={() => tighten({ adjustment_period_allowed: false })}
                  />
                  A fiscal year may have an adjustment period
                </label>
                <label className="inline">
                  <input
                    type="checkbox"
                    checked={policy.lock_move_back_allowed}
                    disabled={!policy.lock_move_back_allowed}
                    onChange={() => tighten({ lock_move_back_allowed: false })}
                  />
                  The lock date may move back
                </label>
                <label>
                  Back-posting limit
                  <select
                    value={policy.back_posting_limit}
                    disabled={policy.back_posting_limit !== "none"}
                    onChange={(event) => tighten({ back_posting_limit: event.target.value as BackPostingLimitKind })}
                  >
                    {limits.map((limit) => (
                      <option key={limit.value} value={limit.value}>
                        {limit.label}
                      </option>
                    ))}
                  </select>
                </label>
                <p className="summary">Longest fiscal year: {policy.max_year_months} months.</p>
                <p className="summary">
                  First year of a business:{" "}
                  {policy.first_year_max_months === null ? "no longer year allowed" : `up to ${policy.first_year_max_months} months`}
                  . Final year of a business that ceases:{" "}
                  {policy.cessation_max_months === null ? "no longer year allowed" : `up to ${policy.cessation_max_months} months`}.
                </p>
              </div>
            )}
          </div>
        </aside>
      </div>
    </main>
  );
}
