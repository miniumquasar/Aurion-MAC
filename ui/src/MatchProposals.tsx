import { useCallback, useEffect, useRef, useState } from "react";

import { send } from "./channel";
import type { MatchProposalView } from "./generated/MatchProposalView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The match proposals: a bank line for which exactly one posting in the books has the same amount
// and a date inside the window. A proposal holds the pair and the criteria met, nothing else.
// Confirming it is your act: it makes the match the way the Reconcile screen does and posts nothing.
export function MatchProposals({ active }: { active: boolean }) {
  const [proposals, setProposals] = useState<MatchProposalView[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_match_proposals", args: { state: "pending" } }, "match_proposals");
    if (reply.ok) {
      setProposals(reply.value.proposals);
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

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

  // Looks at every bank line that is not matched yet, on every bank account.
  const lookForMatches = () => {
    void once(async () => {
      const accountReply = await send({ command: "list_accounts", args: {} }, "account_list");
      if (!accountReply.ok) {
        setNotice({ kind: "refused", code: accountReply.code, detail: accountReply.detail });
        return;
      }
      const lineIds: string[] = [];
      for (const account of accountReply.value.filter((candidate) => candidate.flags.includes("control_bank"))) {
        const lines = await send(
          { command: "list_statement_lines", args: { bank_account: account.account_id, state: "unmatched" } },
          "statement_line_list",
        );
        if (lines.ok) {
          lineIds.push(...lines.value.map((line) => line.line_id));
        }
      }
      const reply = await send({ command: "propose_from_matches", args: { line_ids: lineIds } }, "matches_proposed");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({
        kind: "done",
        text: `${reply.value.proposals.length} proposed. ${reply.value.skipped} bank lines have no single candidate.`,
      });
      await reload();
    });
  };

  const confirm = (proposal: MatchProposalView) => {
    void once(async () => {
      const reply = await send(
        { command: "approve_match", args: { match_proposal_id: proposal.match_proposal_id } },
        "match_approved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        await reload();
        return;
      }
      setNotice({ kind: "done", text: `Match ${reply.value.match_id} made. Nothing was posted.` });
      await reload();
    });
  };

  return (
    <section className="pane" aria-label="Match proposals">
      <div className="pane-body">
        <h2>
          Match proposals <span className="count">{proposals.length}</span>
        </h2>
        <p className="summary">
          A bank line and a posting that agree in amount and fall within the match window, with no other candidate.
          Confirming makes the match; the amounts are checked again as you do.
        </p>
        <Notices notice={notice} />
        <div className="actions">
          <button type="button" onClick={lookForMatches}>
            Look for matches
          </button>
        </div>
      </div>
      {proposals.length === 0 ? (
        <p className="pane-empty">No match is proposed.</p>
      ) : (
        <table aria-label="Match proposals waiting">
          <thead>
            <tr>
              <th scope="col">Date</th>
              <th scope="col">Bank line</th>
              <th scope="col" className="amount">
                Amount
              </th>
              <th scope="col">Posting</th>
              <th scope="col">Agree in</th>
              <th scope="col">
                <span className="visually-hidden">Actions</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {proposals.map((proposal) => (
              <tr key={proposal.match_proposal_id}>
                <td>{proposal.date}</td>
                <td className="narrative">{proposal.description}</td>
                <td className="amount">
                  {proposal.amount} {proposal.currency}
                </td>
                <td>
                  Document {proposal.document_id}, posting {proposal.posting_index + 1}
                </td>
                <td>{proposal.criteria.join(", ")}</td>
                <td>
                  <button type="button" onClick={() => confirm(proposal)}>
                    Confirm match
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}
