import { useEffect, useRef, useState } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AuditActorOption } from "./generated/AuditActorOption";
import type { AuditChainView } from "./generated/AuditChainView";
import type { AuditRowView } from "./generated/AuditRowView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Filters = { from: string; to: string; action: string; actor: string };

const NO_FILTERS: Filters = { from: "", to: "", action: "", actor: "" };

// The Audit log screen: the kernel's audit rows, newest first, a page at a
// time. It only reads. Every value is text the kernel wrote; the one count is
// a list's length.
export function AuditLogScreen({ active, titleId }: ScreenProps) {
  const [filters, setFilters] = useState<Filters>(NO_FILTERS);
  // The filters of the page on screen: "Older rows" continues that list, not what was typed since.
  const [sent, setSent] = useState<Filters>(NO_FILTERS);
  const [rows, setRows] = useState<AuditRowView[]>([]);
  const [older, setOlder] = useState<string | null>(null);
  const [chain, setChain] = useState<AuditChainView | undefined>(undefined);
  const [actions, setActions] = useState<string[]>([]);
  const [actors, setActors] = useState<AuditActorOption[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const read = async (using: Filters, beforeSeq: string | null) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send({ command: "list_audit_events", args: { ...using, before_seq: beforeSeq } }, "audit_log");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice(NO_NOTICE);
      setOlder(reply.value.older_before_seq);
      if (beforeSeq === null) {
        setSent(using);
        setRows(reply.value.rows);
        setChain(reply.value.chain ?? undefined);
        setActions(reply.value.actions);
        setActors(reply.value.actors);
      } else {
        setRows((current) => [...current, ...reply.value.rows]);
        if (reply.value.older_before_seq === null) {
          // The "Older rows" button is about to go; focus must not fall to the page body.
          document.getElementById(titleId)?.focus();
        }
      }
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  useEffect(() => {
    if (active) {
      void read(filters, null);
    }
    // The log is read when the screen is opened; Show reads it again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active]);

  const edit = (changes: Partial<Filters>) => setFilters((current) => ({ ...current, ...changes }));

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Audit log
        </h1>
        <label className="page-head-field">
          From
          <input
            value={filters.from}
            onChange={(event) => edit({ from: event.target.value })}
            placeholder="YYYY-MM-DD"
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
        <label className="page-head-field">
          To
          <input
            value={filters.to}
            onChange={(event) => edit({ to: event.target.value })}
            placeholder="YYYY-MM-DD"
            autoComplete="off"
            inputMode="numeric"
          />
        </label>
        <label className="page-head-field">
          Action
          <select value={filters.action} onChange={(event) => edit({ action: event.target.value })}>
            <option value="">Any action</option>
            {actions.map((action) => (
              <option key={action} value={action}>
                {action}
              </option>
            ))}
          </select>
        </label>
        <label className="page-head-field">
          Actor
          <select value={filters.actor} onChange={(event) => edit({ actor: event.target.value })}>
            <option value="">Anyone</option>
            {actors.map((actor) => (
              <option key={actor.key} value={actor.key}>
                {actor.label}
              </option>
            ))}
          </select>
        </label>
        <button type="button" className="primary" onClick={() => void read(filters, null)} disabled={busy}>
          Show
        </button>
      </header>
      <p className="summary">
        Every act on the books, newest first, as the kernel recorded it. Times are UTC. This screen changes nothing.
      </p>
      <Notices notice={notice} />

      <dl className="stats" aria-label="The audit log on screen">
        <div className="stat">
          <dt>Rows shown</dt>
          <dd>{rows.length}</dd>
        </div>
        <div className="stat stat-key">
          <dt>Chain</dt>
          <dd className="stat-words">
            {chain === undefined ? "–" : chain.ok ? "Verifies" : `Broken at row ${chain.first_bad_seq ?? "unknown"}`}
          </dd>
        </div>
        <div className="stat">
          <dt>Head hash</dt>
          <dd className="stat-words narrative">{chain?.head_hash_short ?? "–"}</dd>
        </div>
      </dl>

      <section className="pane" aria-labelledby="audit-log-rows">
        <div className="pane-body">
          <h2 id="audit-log-rows">Rows</h2>
        </div>
        {rows.length === 0 ? (
          // Nothing is claimed about the rows until a newest page has been read.
          chain === undefined ? null : (
            <p className="pane-empty">
              {chain.ok ? "No audit rows match." : "The chain does not verify, so no rows are shown."}
            </p>
          )
        ) : (
          <table aria-labelledby="audit-log-rows">
            <thead>
              <tr>
                <th scope="col">Time</th>
                <th scope="col">Actor</th>
                <th scope="col">Action</th>
                <th scope="col">Subject</th>
                <th scope="col">Row</th>
                <th scope="col">Hash</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((row) => (
                <tr key={row.seq}>
                  <td>{row.utc}</td>
                  <td>{row.actor}</td>
                  <td>{row.action}</td>
                  <td>{row.object_ref}</td>
                  <td>{row.seq}</td>
                  <td className="narrative" title={row.hash}>
                    {row.hash_short}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        {older === null ? null : (
          <div className="pane-foot">
            <button type="button" onClick={() => void read(sent, older)} disabled={busy}>
              Older rows
            </button>
          </div>
        )}
      </section>
    </main>
  );
}
