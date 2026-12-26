import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { JournalLine } from "./generated/JournalLine";
import { NO_NOTICE, Notices } from "./Notices";
import { SecondBooksPanel } from "./SecondBooksPanel";
import type { Notice } from "./Notices";

type Line = JournalLine & { key: string };

const blankLine = (): Line => ({ key: crypto.randomUUID(), account_id: "", debit: "", credit: "", narrative: "" });

// The Group book screen (the unified gate): the Owner makes this vault's empty book a group
// book, once and for good; in a group book a person posts eliminations, which an entity's own
// books refuse. The worksheet beside it reads the members' returns and posts nothing.
export function GroupBookScreen({ active, titleId }: ScreenProps) {
  const [isGroup, setIsGroup] = useState<boolean | null>(null);
  const [unified, setUnified] = useState(false);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [date, setDate] = useState(today);
  const [narrative, setNarrative] = useState("");
  const [lines, setLines] = useState<Line[]>([blankLine(), blankLine()]);
  const [postKey, setPostKey] = useState(() => crypto.randomUUID());
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const status = await send({ command: "group_status", args: {} }, "group_status");
    if (status.ok) {
      setIsGroup(status.value);
    } else {
      setNotice({ kind: "refused", code: status.code });
    }
    const features = await send({ command: "later_features", args: {} }, "later_features");
    if (features.ok) {
      setUnified(features.value.unified);
    }
    const chart = await send({ command: "list_accounts", args: {} }, "account_list");
    if (chart.ok) {
      setAccounts(chart.value.filter((account) => account.active));
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const guarded = async (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    await work();
    inFlight.current = false;
    setBusy(false);
  };

  const declare = () =>
    guarded(async () => {
      const reply = await send({ command: "declare_group_book", args: {} }, "master_data_receipt");
      if (reply.ok) {
        setNotice({ kind: "done", text: "This vault's book is now a group book." });
        await reload();
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    });

  // The Owner turns the group workspace (the unified later feature) on or off.
  const toggle = () =>
    guarded(async () => {
      const reply = await send(
        { command: "save_vault_setting", args: { change: { kind: "later_feature", feature: "unified", enabled: !unified, port: null } } },
        "master_data_receipt",
      );
      if (reply.ok) {
        setNotice({ kind: "done", text: `The group workspace is now ${unified ? "off" : "on"}.` });
        await reload();
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    });

  const edit = (key: string, changes: Partial<Line>) =>
    setLines((current) => current.map((line) => (line.key === key ? { ...line, ...changes } : line)));

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void guarded(async () => {
      const sent = lines
        .filter((line) => line.account_id !== "" || line.debit !== "" || line.credit !== "")
        .map(({ account_id, debit, credit, narrative: text }) => ({ account_id, debit, credit, narrative: text }));
      const reply = await send(
        { command: "post_elimination", args: { date, narrative, lines: sent, idempotency_key: postKey } },
        "commit_receipt",
      );
      if (reply.ok) {
        setNotice({ kind: "done", text: `Posted elimination ${reply.value.journal_code}-${reply.value.number}.` });
        setLines([blankLine(), blankLine()]);
        setNarrative("");
        setPostKey(crypto.randomUUID());
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Group book
        </h1>
      </header>
      <p className="summary">
        The group workspace is {unified ? "on" : "off"} for this vault.
        {unified ? "" : " Eliminations cannot be posted until it is on."}{" "}
        <button type="button" id="group-unified-toggle" disabled={busy} onClick={() => void toggle()}>
          {unified ? "Turn the group workspace off" : "Turn the group workspace on"}
        </button>
      </p>
      <Notices notice={notice} />
      {isGroup === null ? null : isGroup ? (
        <p className="summary">This vault's book is a group book. Eliminations are posted here, never in an entity's own books.</p>
      ) : (
        <div className="summary">
          <p>
            This vault's book is an entity's own book, so it takes no eliminations. The Owner can make it a group book
            while it has no documents. That cannot be undone.
          </p>
          <button type="button" id="group-book-declare" disabled={busy} onClick={() => void declare()}>
            Make this a group book
          </button>
        </div>
      )}

      {isGroup ? (
        <form className="pane" onSubmit={onSubmit} aria-labelledby="group-elimination-title">
          <div className="pane-body">
            <h2 id="group-elimination-title">Post an elimination</h2>
            <div className="fields">
              <label>
                Date
                <input type="date" value={date} onChange={(event) => setDate(event.target.value)} required />
              </label>
              <label>
                Narrative
                <input
                  id="group-elimination-narrative"
                  value={narrative}
                  onChange={(event) => setNarrative(event.target.value)}
                  autoComplete="off"
                  required
                />
              </label>
            </div>
            <table className="grid" aria-label="Elimination lines">
              <thead>
                <tr>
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
                {lines.map((line, index) => (
                  <tr key={line.key}>
                    <td>
                      <select
                        aria-label={`Account of line ${index + 1}`}
                        value={line.account_id}
                        onChange={(event) => edit(line.key, { account_id: event.target.value })}
                      >
                        <option value="">Choose an account</option>
                        {accounts.map((account) => (
                          <option key={account.account_id} value={account.account_id}>
                            {account.code} {account.name}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <input
                        className="amount"
                        aria-label={`Debit of line ${index + 1}`}
                        value={line.debit}
                        onChange={(event) => edit(line.key, { debit: event.target.value })}
                        inputMode="decimal"
                        autoComplete="off"
                      />
                    </td>
                    <td>
                      <input
                        className="amount"
                        aria-label={`Credit of line ${index + 1}`}
                        value={line.credit}
                        onChange={(event) => edit(line.key, { credit: event.target.value })}
                        inputMode="decimal"
                        autoComplete="off"
                      />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <div className="actions">
              <button type="button" disabled={busy} onClick={() => setLines((current) => [...current, blankLine()])}>
                Add a line
              </button>
              <button type="submit" className="primary" disabled={busy}>
                Post elimination
              </button>
            </div>
          </div>
        </form>
      ) : null}
      {isGroup ? null : <SecondBooksPanel active={active} accounts={accounts} />}
    </main>
  );
}
