import { useCallback, useEffect, useState } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ClientStatusView } from "./generated/ClientStatusView";
import type { VaultEntry } from "./generated/VaultEntry";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { useAppState } from "./session";

type PracticeConsoleProps = ScreenProps & { onChoose: (path: string) => void };

// The Practice console: every client vault in the library, and the figures of the one that is
// open. Each vault has its own passphrase, so only the open vault is read, when the screen is
// shown or refreshed; no figure is kept outside its vault. Every count is the kernel's. Nothing
// here posts or changes anything: Open hands the folder to the Library, which asks the passphrase.
export function PracticeConsoleScreen({ active, titleId, onChoose }: PracticeConsoleProps) {
  const { session, openPath, pendingRestore } = useAppState();
  const sessionId = session?.session_id;
  // A restored copy is not a library row; openPath still names the vault opened before it.
  const onCopy = pendingRestore !== undefined && pendingRestore.session.session_id === sessionId;
  const [entries, setEntries] = useState<VaultEntry[]>([]);
  const [status, setStatus] = useState<ClientStatusView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);

  const read = useCallback(async () => {
    setStatus(undefined);
    const listed = await send({ command: "list_vaults", args: {} }, "vault_list");
    if (!listed.ok) {
      setNotice({ kind: "refused", code: listed.code, detail: listed.detail });
      return;
    }
    setEntries(listed.value);
    if (sessionId === undefined) {
      setNotice(NO_NOTICE);
      return;
    }
    const reply = await send({ command: "client_status", args: {} }, "client_status");
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setNotice(NO_NOTICE);
    setStatus(reply.value);
  }, [sessionId]);

  useEffect(() => {
    if (active) {
      void read();
    } else {
      setStatus(undefined);
    }
  }, [active, read]);

  const isOpen = (entry: VaultEntry) => sessionId !== undefined && !onCopy && entry.path === openPath;
  const rows = [...entries.filter(isOpen), ...entries.filter((entry) => !isOpen(entry))];

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Practice console
        </h1>
        {sessionId === undefined ? (
          <span className="status status-pending">No client open</span>
        ) : status === undefined ? (
          <span className="status status-pending">Not read</span>
        ) : (
          <span className="status status-pass">Read at {status.read_at}</span>
        )}
      </header>
      <p className="summary">
        Every client vault in the library. Each vault has its own passphrase, so figures are read only from the client that is
        open, when you look, and are never kept outside its vault. Nothing here posts or changes anything.
      </p>
      <Notices notice={notice} />
      <dl className="stats">
        <div className="stat stat-key">
          <dt>Needs attention</dt>
          <dd>{status === undefined ? "–" : String(status.attention)}</dd>
        </div>
        <div className="stat">
          <dt>Clients</dt>
          <dd>{String(entries.length)}</dd>
        </div>
      </dl>
      <div className="workbench">
        <section className="pane" aria-labelledby="console-list-title">
          <div className="pane-body">
            <h2 id="console-list-title">
              Clients <span className="count">{entries.length}</span>
            </h2>
            {entries.length === 0 ? <p className="pane-empty">No vault has been opened or created on this computer yet.</p> : null}
          </div>
          {entries.length === 0 ? null : (
            <table className="grid" aria-labelledby="console-list-title">
              <thead>
                <tr>
                  <th scope="col">Client</th>
                  <th scope="col">Folder</th>
                  <th scope="col">Last opened</th>
                  <th scope="col">Lock date</th>
                  <th scope="col">Close checks</th>
                  <th scope="col" className="amount">
                    Open proposals
                  </th>
                  <th scope="col" className="amount">
                    Unposted drafts
                  </th>
                  <th scope="col">Last backup</th>
                  <th scope="col" className="amount">
                    Needs attention
                  </th>
                  <th scope="col">Go</th>
                </tr>
              </thead>
              <tbody>
                {rows.map((entry, index) =>
                  isOpen(entry) ? (
                    <tr key={entry.path} className="row-current">
                      <th scope="row">{entry.name}</th>
                      <td className="name">{entry.path}</td>
                      <td>{entry.last_opened}</td>
                      {status === undefined ? (
                        <td colSpan={6}>Not read yet.</td>
                      ) : (
                        <>
                          <td>{status.lock_date ?? "None set"}</td>
                          <td>{`${status.checks_passed} of ${status.checks_total} pass`}</td>
                          <td className="amount">{String(status.open_proposals)}</td>
                          <td className="amount">{String(status.unposted_drafts)}</td>
                          <td>{status.last_backup ?? "None made"}</td>
                          <td className="amount">{String(status.attention)}</td>
                        </>
                      )}
                      <td>Open now</td>
                    </tr>
                  ) : (
                    <tr key={entry.path}>
                      <th scope="row">{entry.name}</th>
                      <td className="name">{entry.path}</td>
                      <td>{entry.last_opened}</td>
                      <td colSpan={6}>Figures are read only while this client is open.</td>
                      <td>
                        <button
                          type="button"
                          id={`console-open-${index}`}
                          aria-label={`Open ${entry.name}`}
                          onClick={() => onChoose(entry.path)}
                        >
                          Open
                        </button>
                      </td>
                    </tr>
                  ),
                )}
              </tbody>
            </table>
          )}
        </section>
        <aside className="pane pane-detail" aria-labelledby="console-client-title">
          <div className="pane-body">
            <h2 id="console-client-title">This client</h2>
            {sessionId === undefined ? (
              <p className="pane-empty">No client is open. Choose Open on a row.</p>
            ) : (
              <>
                {onCopy ? (
                  <p>A restored copy is open, not a client in the library.</p>
                ) : status === undefined ? (
                  <p className="pane-empty">Not read yet.</p>
                ) : (
                  <p>
                    Read from the open vault at {status.read_at}; close checks for {status.close_month}.
                  </p>
                )}
                <button type="button" id="console-refresh" onClick={() => void read()}>
                  Refresh this client
                </button>
              </>
            )}
          </div>
        </aside>
      </div>
    </main>
  );
}
