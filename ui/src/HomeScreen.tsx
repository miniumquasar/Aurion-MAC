import { useCallback, useEffect, useRef, useState } from "react";

import type { Screen, ScreenProps } from "./App";
import { send } from "./channel";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type HomeProps = ScreenProps & { onNavigate: (screen: Screen) => void };

// What waits for a person, as counts of rows the kernel listed.
type Waiting = {
  proposals: number;
  blue: number;
  matches: number;
  unmatchedLines: string[];
  openPeriods: number;
};

// The first page of an open vault: the work that waits for a person, and one
// action that prepares the repeated work. Preparing only makes proposals; a
// person approves each one on the screen it opens.
export function HomeScreen({ active, titleId, onNavigate }: HomeProps) {
  const [waiting, setWaiting] = useState<Waiting | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const read = useCallback(async (): Promise<Waiting | undefined> => {
    const [queue, matches, periods, accounts] = await Promise.all([
      send({ command: "list_queue", args: {} }, "proposal_queue"),
      send({ command: "list_match_proposals", args: { state: "pending" } }, "match_proposals"),
      send({ command: "list_statutory_periods", args: {} }, "statutory_period_list"),
      send({ command: "list_accounts", args: {} }, "account_list"),
    ]);
    if (!queue.ok || !matches.ok || !periods.ok || !accounts.ok) {
      const failed = [queue, matches, periods, accounts].find((reply) => !reply.ok);
      if (failed !== undefined && !failed.ok) {
        setNotice({ kind: "refused", code: failed.code, detail: failed.detail });
      }
      return undefined;
    }
    const unmatchedLines: string[] = [];
    for (const account of accounts.value.filter((candidate) => candidate.flags.includes("control_bank"))) {
      const lines = await send(
        { command: "list_statement_lines", args: { bank_account: account.account_id, state: "unmatched" } },
        "statement_line_list",
      );
      if (lines.ok) {
        unmatchedLines.push(...lines.value.map((line) => line.line_id));
      }
    }
    const next = {
      proposals: queue.value.proposals.length,
      blue: queue.value.blue_set.proposal_ids.length,
      matches: matches.value.proposals.length,
      unmatchedLines,
      openPeriods: periods.value.filter((period) => period.state === "open").length,
    };
    setWaiting(next);
    return next;
  }, []);

  useEffect(() => {
    if (active) {
      void read();
    }
  }, [active, read]);

  // Learns the rules from the approvals so far, then proposes a coding or a
  // match for every bank line still open. Nothing is posted here.
  const prepare = async () => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const now = await read();
      if (now === undefined) {
        return;
      }
      const index = await send({ command: "rebuild_rule_index", args: {} }, "rule_index");
      if (!index.ok) {
        setNotice({ kind: "refused", code: index.code, detail: index.detail });
        return;
      }
      const matched = await send({ command: "propose_from_matches", args: { line_ids: now.unmatchedLines } }, "matches_proposed");
      if (!matched.ok) {
        setNotice({ kind: "refused", code: matched.code, detail: matched.detail });
        return;
      }
      const coded = await send({ command: "propose_from_rules", args: { line_ids: now.unmatchedLines } }, "proposed");
      if (!coded.ok) {
        setNotice({ kind: "refused", code: coded.code, detail: coded.detail });
        return;
      }
      setNotice({
        kind: "done",
        text: `Prepared ${matched.value.proposals.length} match(es) and ${coded.value.proposals.length} coding(s) from ${index.value.rules} rule(s). Nothing is posted until you approve it.`,
      });
      await read();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const jobs: { id: string; label: string; count: number | undefined; screen: Screen; open: string }[] = [
    { id: "proposals", label: "Codings proposed for bank lines", count: waiting?.proposals, screen: "proposals", open: "Review" },
    { id: "matches", label: "Matches proposed between bank lines and postings", count: waiting?.matches, screen: "proposals", open: "Review" },
    { id: "lines", label: "Bank lines not matched yet", count: waiting?.unmatchedLines.length, screen: "reconcile", open: "Reconcile" },
    { id: "periods", label: "Statutory periods still open", count: waiting?.openPeriods, screen: "statutory", open: "Open" },
  ];

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Home
        </h1>
        <span className="status status-pending">{waiting === undefined ? "Not read" : `${waiting.proposals + waiting.matches} waiting for you`}</span>
      </header>
      <p className="summary">
        The work that waits for a person in this client. Preparing the work proposes a coding or a match for each open bank
        line from the treatments you have approved before; a new treatment is always left for you.
      </p>
      <Notices notice={notice} />
      <dl className="stats">
        <div className="stat stat-key">
          <dt>Proposals waiting</dt>
          <dd>{waiting?.proposals ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Ready to release together</dt>
          <dd>{waiting?.blue ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Matches proposed</dt>
          <dd>{waiting?.matches ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Bank lines not matched</dt>
          <dd>{waiting?.unmatchedLines.length ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Statutory periods open</dt>
          <dd>{waiting?.openPeriods ?? "–"}</dd>
        </div>
      </dl>
      <div className="workbench">
        <section className="pane" aria-labelledby="home-jobs-title">
          <div className="pane-body">
            <h2 id="home-jobs-title">Needs you</h2>
          </div>
          <table>
            <thead>
              <tr>
                <th scope="col">Work</th>
                <th scope="col" className="amount">
                  Waiting
                </th>
                <th scope="col">Go to</th>
              </tr>
            </thead>
            <tbody>
              {jobs.map((job) => (
                <tr key={job.id}>
                  <td>{job.label}</td>
                  <td className="amount">{job.count ?? "–"}</td>
                  <td>
                    <button type="button" id={`home-open-${job.id}`} onClick={() => onNavigate(job.screen)}>
                      {job.open}
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </section>
        <aside className="pane pane-detail" aria-labelledby="home-prepare-title">
          <div className="pane-body">
            <h2 id="home-prepare-title">Prepare the work</h2>
            <p className="summary">
              Rebuilds the rules from your earlier approvals, then proposes matches and codings for the open bank lines.
              Only a person posts: each proposal waits on the Proposals screen.
            </p>
            <button type="button" id="home-prepare" className="primary" onClick={() => void prepare()} disabled={busy}>
              {busy ? "Preparing" : "Prepare the work"}
            </button>
          </div>
        </aside>
      </div>
    </main>
  );
}
