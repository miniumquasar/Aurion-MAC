import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import { colourText, whyNotBlue } from "./colours";
import { MatchProposals } from "./MatchProposals";
import type { AccountRecord } from "./generated/AccountRecord";
import type { BlueSetView } from "./generated/BlueSetView";
import type { ProposalPayload } from "./generated/ProposalPayload";
import type { ProposalView } from "./generated/ProposalView";
import type { TaxCodeRecord } from "./generated/TaxCodeRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Editing = { id: string; account: string; tax: string; narrative: string };
type Rejecting = { id: string; reason: string };

// Who made the proposal. A treatment skill proposes as a rule; its rule id
// names the skill, the version and the rule.
function proposedBy(proposal: ProposalView): string {
  const ruleId = proposal.payload.rule_id;
  if (ruleId?.startsWith("skill:")) {
    return `A treatment skill (${ruleId})`;
  }
  return proposal.proposer === "rule" ? "A rule" : "A model";
}

// The Proposals screen: the classifications a rule or a model proposed for bank lines no one has
// coded yet. A proposal holds a classification only; the amount is the bank line's and the tax is
// worked out by the kernel when a person approves. Enter on a row approves it as it is, E edits
// the classification and approves it, R rejects it with a reason. Nothing posts without that act.
export function ProposalsScreen({ active, titleId }: ScreenProps) {
  const [queue, setQueue] = useState<ProposalView[]>([]);
  const [blue, setBlue] = useState<BlueSetView>({ proposal_ids: [], digest: "" });
  const [lastBatch, setLastBatch] = useState<string | undefined>(undefined);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [taxCodes, setTaxCodes] = useState<TaxCodeRecord[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [editing, setEditing] = useState<Editing | undefined>(undefined);
  const [rejecting, setRejecting] = useState<Rejecting | undefined>(undefined);
  const [tab, setTab] = useState<"all" | "rule" | "model" | "blue">("all");
  const [chosenId, setChosenId] = useState<string | undefined>(undefined);
  const inFlight = useRef(false);

  // The list on screen: the whole queue, or the part of it the chosen tab names.
  const byRule = queue.filter((proposal) => proposal.proposer === "rule");
  const byModel = queue.filter((proposal) => proposal.proposer !== "rule");
  const inBlue = queue.filter((proposal) => blue.proposal_ids.includes(proposal.proposal_id));
  const shown = tab === "all" ? queue : tab === "rule" ? byRule : tab === "model" ? byModel : inBlue;

  const reload = useCallback(async () => {
    const [queueReply, accountReply, taxReply] = await Promise.all([
      send({ command: "list_queue", args: {} }, "proposal_queue"),
      send({ command: "list_accounts", args: {} }, "account_list"),
      send({ command: "list_tax_codes", args: {} }, "tax_code_list"),
    ]);
    if (queueReply.ok) {
      setQueue(queueReply.value.proposals);
      setBlue(queueReply.value.blue_set);
    } else {
      setNotice({ kind: "refused", code: queueReply.code, detail: queueReply.detail });
    }
    if (accountReply.ok) {
      setAccounts(accountReply.value.filter((account) => account.active && !account.flags.includes("control_bank")));
    }
    if (taxReply.ok) {
      setTaxCodes(taxReply.value.filter((code) => code.state === "active"));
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

  const accountText = (id: string) => {
    const account = accounts.find((candidate) => candidate.account_id === id);
    return account === undefined ? `account ${id}` : `${account.code} ${account.name}`;
  };
  const taxText = (id: string | null | undefined) => {
    if (id === null || id === undefined) {
      return "no tax code";
    }
    return taxCodes.find((candidate) => candidate.tax_code_id === id)?.name ?? `tax code ${id}`;
  };

  const focusRow = (index: number) => {
    const next = shown[index + 1] ?? shown[index - 1];
    if (next !== undefined) {
      window.setTimeout(() => document.getElementById(`proposal-${next.proposal_id}`)?.focus(), 0);
    }
  };

  const approve = (proposal: ProposalView, index: number, edit?: ProposalPayload) => {
    void once(async () => {
      const reply = await send(
        { command: "approve", args: { proposal_id: proposal.proposal_id, edit: edit ?? null } },
        "approved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        await reload();
        return;
      }
      setEditing(undefined);
      setNotice({
        kind: "done",
        text: `Posted ${reply.value.journal_code}-${reply.value.number}. ${colourText(reply.value.colour)}.`,
      });
      focusRow(index);
      await reload();
    });
  };

  const submitEdit = (event: FormEvent, proposal: ProposalView, index: number) => {
    event.preventDefault();
    if (editing === undefined) {
      return;
    }
    const account = accounts.find((candidate) => candidate.code === editing.account.trim());
    if (account === undefined) {
      setNotice({ kind: "refused", code: "NotFound", detail: `no account has the code ${editing.account}` });
      return;
    }
    const tax = taxCodes.find((candidate) => candidate.name === editing.tax.trim());
    if (tax === undefined) {
      setNotice({ kind: "refused", code: "NotFound", detail: `no tax code is named ${editing.tax}` });
      return;
    }
    approve(proposal, index, {
      ...proposal.payload,
      account_id: account.account_id,
      tax_code_id: tax.tax_code_id,
      narrative: editing.narrative,
    });
  };

  const submitReject = (event: FormEvent, proposal: ProposalView, index: number) => {
    event.preventDefault();
    if (rejecting === undefined) {
      return;
    }
    void once(async () => {
      const reply = await send(
        { command: "reject", args: { proposal_id: proposal.proposal_id, reason: rejecting.reason } },
        "rejected",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setRejecting(undefined);
      setNotice({ kind: "done", text: "Rejected. Nothing was posted." });
      focusRow(index);
      await reload();
    });
  };

  // One act releases the whole Blue set. The digest is the one the screen showed: if the books
  // changed meanwhile, the kernel refuses with SetChanged and the screen reads the set again.
  const releaseBlue = () => {
    void once(async () => {
      const reply = await send(
        { command: "batch_approve", args: { proposal_ids: blue.proposal_ids, digest: blue.digest } },
        "batch_approved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        await reload();
        return;
      }
      setLastBatch(reply.value.batch_id);
      setNotice({ kind: "done", text: `Released ${reply.value.members.length} Blue proposals as batch ${reply.value.batch_id}.` });
      await reload();
    });
  };

  const reverseBatch = () => {
    if (lastBatch === undefined) {
      return;
    }
    void once(async () => {
      const reply = await send({ command: "reverse_batch", args: { batch_id: lastBatch } }, "batch_reversed");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({ kind: "done", text: `Batch ${reply.value.batch_id} reversed: ${reply.value.reversal_ids.length} reversal documents posted.` });
      setLastBatch(undefined);
      await reload();
    });
  };

  const startEdit = (proposal: ProposalView) => {
    setRejecting(undefined);
    setEditing({
      id: proposal.proposal_id,
      account: accounts.find((candidate) => candidate.account_id === proposal.payload.account_id)?.code ?? "",
      tax: taxCodes.find((candidate) => candidate.tax_code_id === proposal.payload.tax_code_id)?.name ?? "",
      narrative: proposal.payload.narrative,
    });
    window.setTimeout(() => document.getElementById("proposal-edit-account")?.focus(), 0);
  };

  const startReject = (proposal: ProposalView) => {
    setEditing(undefined);
    setRejecting({ id: proposal.proposal_id, reason: "" });
    window.setTimeout(() => document.getElementById("proposal-reject-reason")?.focus(), 0);
  };

  const onRowKey = (event: KeyboardEvent, proposal: ProposalView, index: number) => {
    const plain = !event.ctrlKey && !event.metaKey && !event.altKey;
    if (!plain || event.target !== event.currentTarget) {
      return;
    }
    const key = event.key.toLowerCase();
    if (event.key === "Enter") {
      event.preventDefault();
      approve(proposal, index);
    } else if (key === "e") {
      event.preventDefault();
      startEdit(proposal);
    } else if (key === "r") {
      event.preventDefault();
      startReject(proposal);
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault();
      const next = shown[index + (event.key === "ArrowDown" ? 1 : -1)];
      if (next !== undefined) {
        document.getElementById(`proposal-${next.proposal_id}`)?.focus();
      }
    }
  };

  const chosen = shown.find((proposal) => proposal.proposal_id === chosenId) ?? shown[0];
  const chosenIndex = chosen === undefined ? -1 : shown.indexOf(chosen);

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Proposals
        </h1>
        <span className={queue.length === 0 ? "status status-pass" : "status status-pending"}>
          {queue.length === 0 ? "Nothing waiting" : `${queue.length} waiting`}
        </span>
      </header>
      <p className="summary">
        A rule or a model proposes how to code a bank line. The amount is the bank line&apos;s and the tax is worked out
        when you approve. On a row: Enter approves it as it is, E edits it and approves, R rejects it with a reason.
        Nothing is posted until you do one of these.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-labelledby="proposals-list-title">
          <div className="tabs" role="tablist" aria-label="Proposals">
            <button type="button" role="tab" className="tab" aria-selected={tab === "all"} onClick={() => setTab("all")}>
              All <span className="count">{queue.length}</span>
            </button>
            <button type="button" role="tab" className="tab" aria-selected={tab === "rule"} onClick={() => setTab("rule")}>
              From a rule <span className="count">{byRule.length}</span>
            </button>
            <button type="button" role="tab" className="tab" aria-selected={tab === "model"} onClick={() => setTab("model")}>
              From a model <span className="count">{byModel.length}</span>
            </button>
            <button type="button" role="tab" className="tab" aria-selected={tab === "blue"} onClick={() => setTab("blue")}>
              Blue set <span className="count">{inBlue.length}</span>
            </button>
          </div>
          <h2 id="proposals-list-title" className="visually-hidden">
            {tab === "all" ? "Proposals waiting" : tab === "rule" ? "Proposals from a rule" : tab === "model" ? "Proposals from a model" : "Proposals in the Blue set"}
          </h2>
          {shown.length === 0 ? (
            <p className="pane-empty">{queue.length === 0 ? "No proposal is waiting." : "No proposal of this kind is waiting."}</p>
          ) : (
            <table aria-labelledby="proposals-list-title">
              <thead>
                <tr>
                  <th scope="col">Date</th>
                  <th scope="col">Bank line</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col">Proposed by</th>
                  <th scope="col">Account</th>
                  <th scope="col">Tax code</th>
                </tr>
              </thead>
              <tbody>
                {shown.map((proposal, index) => (
                  <tr
                    key={proposal.proposal_id}
                    id={`proposal-${proposal.proposal_id}`}
                    tabIndex={0}
                    className={chosen?.proposal_id === proposal.proposal_id ? "row-action row-current" : "row-action"}
                    aria-selected={chosen?.proposal_id === proposal.proposal_id}
                    onFocus={() => setChosenId(proposal.proposal_id)}
                    onClick={() => setChosenId(proposal.proposal_id)}
                    onKeyDown={(event) => onRowKey(event, proposal, index)}
                  >
                    <th scope="row">{proposal.date}</th>
                    <td className="narrative">{proposal.description}</td>
                    <td className="amount">
                      {proposal.amount} {proposal.currency}
                    </td>
                    <td>{proposedBy(proposal)}</td>
                    <td>{accountText(proposal.payload.account_id)}</td>
                    <td>{taxText(proposal.payload.tax_code_id)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The chosen proposal and the Blue set">
          {chosen === undefined ? (
            <div className="pane-body">
              <h2>Proposal</h2>
              <p className="pane-empty">Choose a proposal to see its coding and to approve, edit or reject it.</p>
            </div>
          ) : (
            <ProposalDetail
              proposal={chosen}
              account={accountText(chosen.payload.account_id)}
              tax={taxText(chosen.payload.tax_code_id)}
              editing={editing?.id === chosen.proposal_id ? editing : undefined}
              rejecting={rejecting?.id === chosen.proposal_id ? rejecting : undefined}
              onApprove={() => approve(chosen, chosenIndex)}
              onEdit={() => startEdit(chosen)}
              onReject={() => startReject(chosen)}
              onEditChange={setEditing}
              onRejectChange={setRejecting}
              onEditSubmit={(event) => submitEdit(event, chosen, chosenIndex)}
              onRejectSubmit={(event) => submitReject(event, chosen, chosenIndex)}
              onCancel={() => {
                setEditing(undefined);
                setRejecting(undefined);
                document.getElementById(`proposal-${chosen.proposal_id}`)?.focus();
              }}
            />
          )}
          {(blue.proposal_ids.length > 0 || lastBatch !== undefined) && (
            <div className="pane-foot">
              {blue.proposal_ids.length > 0 && (
                <div role="group" aria-label="The Blue set">
                  <h2>Blue set</h2>
                  <p className="summary">
                    {blue.proposal_ids.length} rule proposal{blue.proposal_ids.length === 1 ? "" : "s"} can be released
                    together: each rests on at least two earlier approvals of the same coding and every guardrail is
                    clear. Releasing is your act; the books are checked again as it runs, and one that no longer
                    qualifies stops the whole set.
                  </p>
                  <div className="actions">
                    <button type="button" className="primary" onClick={releaseBlue}>
                      Approve the Blue set
                    </button>
                  </div>
                </div>
              )}
              {lastBatch !== undefined && (
                <div role="group" aria-label="The last batch">
                  <p className="summary">Batch {lastBatch} was released. Reversing it posts a reversal for every document of the batch, or none.</p>
                  <div className="actions">
                    <button type="button" onClick={reverseBatch}>
                      Reverse batch {lastBatch}
                    </button>
                  </div>
                </div>
              )}
            </div>
          )}
        </aside>

        <MatchProposals active={active} />
      </div>
    </main>
  );
}

type DetailProps = {
  proposal: ProposalView;
  account: string;
  tax: string;
  editing: Editing | undefined;
  rejecting: Rejecting | undefined;
  onApprove: () => void;
  onEdit: () => void;
  onReject: () => void;
  onEditChange: (value: Editing) => void;
  onRejectChange: (value: Rejecting) => void;
  onEditSubmit: (event: FormEvent) => void;
  onRejectSubmit: (event: FormEvent) => void;
  onCancel: () => void;
};

function ProposalDetail(props: DetailProps) {
  const { proposal, editing, rejecting } = props;
  const label = `${proposal.description}, ${proposal.amount}`;
  const escape = (event: KeyboardEvent) => {
    if (event.key === "Escape") {
      event.preventDefault();
      props.onCancel();
    }
  };
  return (
    <div className="pane-body">
      <h2 className="narrative">{proposal.description}</h2>
      <dl className="facts">
        <dt>Date</dt>
        <dd>{proposal.date}</dd>
        <dt>Amount</dt>
        <dd className="amount">
          {proposal.amount} {proposal.currency}
        </dd>
        <dt>Proposed by</dt>
        <dd>{proposedBy(proposal)}</dd>
        <dt>Account</dt>
        <dd>{props.account}</dd>
        <dt>Tax code</dt>
        <dd>{props.tax}</dd>
        <dt>Narrative</dt>
        <dd>{proposal.payload.narrative}</dd>
        <dt>Blue</dt>
        <dd>{proposal.guardrail === null ? "Not a rule proposal" : proposal.guardrail.clear ? "Ready: every guardrail is clear" : `Not Blue: ${whyNotBlue(proposal.guardrail.failed)}`}</dd>
      </dl>
      <div className="actions">
        <button type="button" className="primary" onClick={props.onApprove} aria-label={`Approve ${label}`}>
          Approve <kbd>Enter</kbd>
        </button>
        <button type="button" onClick={props.onEdit} aria-label={`Edit ${label}`}>
          Edit <kbd>E</kbd>
        </button>
        <button type="button" onClick={props.onReject} aria-label={`Reject ${label}`}>
          Reject <kbd>R</kbd>
        </button>
      </div>
      {editing !== undefined && (
        <form role="group" aria-label={`Edit ${label}`} onSubmit={props.onEditSubmit} onKeyDown={escape}>
          <div className="fields">
            <label>
              Account code
              <input
                id="proposal-edit-account"
                value={editing.account}
                onChange={(event) => props.onEditChange({ ...editing, account: event.target.value })}
                autoComplete="off"
                required
              />
            </label>
            <label>
              Tax code
              <input
                value={editing.tax}
                onChange={(event) => props.onEditChange({ ...editing, tax: event.target.value })}
                autoComplete="off"
                required
              />
            </label>
            <label className="wide">
              Narrative
              <input
                value={editing.narrative}
                onChange={(event) => props.onEditChange({ ...editing, narrative: event.target.value })}
                autoComplete="off"
              />
            </label>
          </div>
          <div className="actions">
            <button type="submit" className="primary">
              Approve edited <kbd>Enter</kbd>
            </button>
            <button type="button" onClick={props.onCancel}>
              Cancel <kbd>Esc</kbd>
            </button>
          </div>
        </form>
      )}
      {rejecting !== undefined && (
        <form role="group" aria-label={`Reject ${label}`} onSubmit={props.onRejectSubmit} onKeyDown={escape}>
          <div className="fields">
            <label className="wide">
              Reason
              <input
                id="proposal-reject-reason"
                value={rejecting.reason}
                onChange={(event) => props.onRejectChange({ ...rejecting, reason: event.target.value })}
                autoComplete="off"
                required
              />
            </label>
          </div>
          <div className="actions">
            <button type="submit" className="primary">
              Reject <kbd>Enter</kbd>
            </button>
            <button type="button" onClick={props.onCancel}>
              Cancel <kbd>Esc</kbd>
            </button>
          </div>
        </form>
      )}
    </div>
  );
}
