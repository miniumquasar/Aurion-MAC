import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { Screen, ScreenProps } from "./App";
import { send } from "./channel";
import { closeText } from "./closeText";
import type { VaultEntry } from "./generated/VaultEntry";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { setOpenPath, setPendingRestore, setSession, useAppState } from "./session";

// `choice`: a folder another screen asks to open; a new object each time, so the same folder chosen twice still fills in.
type LibraryProps = ScreenProps & { onNavigate: (screen: Screen) => void; choice: { path: string } | undefined };

// The Library screen: the client vaults this computer knows, most recently opened first. The list
// holds only each vault's folder, name and the time it was last opened; no client figure is kept
// outside its vault. One vault is open at a time: opening another closes the open one first, which
// writes its automatic local snapshot, and the result of that snapshot is shown.
export function LibraryScreen({ active, titleId, onNavigate, choice }: LibraryProps) {
  const { session } = useAppState();
  const [entries, setEntries] = useState<VaultEntry[]>([]);
  const [path, setPath] = useState("");
  const [secret, setSecret] = useState("");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_vaults", args: {} }, "vault_list");
    if (reply.ok) {
      setEntries(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  useEffect(() => {
    if (choice !== undefined) {
      setPath(choice.path);
      setSecret("");
      setNotice(NO_NOTICE);
    }
  }, [choice]);

  const guarded = async (work: () => Promise<void>) => {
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

  // Closes the open vault, if there is one, and returns what the person is told about it.
  const closeOpenVault = async (): Promise<string | undefined | false> => {
    if (session === undefined) {
      return undefined;
    }
    const closed = await send({ command: "close_vault", args: {} }, "close_report");
    if (!closed.ok) {
      setNotice({ kind: "refused", code: closed.code, detail: closed.detail });
      return false;
    }
    setSession(undefined);
    setPendingRestore(undefined);
    return closeText(closed.value);
  };

  const onClose = () =>
    void guarded(async () => {
      const told = await closeOpenVault();
      if (typeof told === "string") {
        setNotice({ kind: "done", text: told });
        onNavigate("library");
        await reload();
      }
    });

  const onOpen = (event: FormEvent) => {
    event.preventDefault();
    void guarded(async () => {
      if (path.trim() === "" || secret === "") {
        setNotice({ kind: "refused", code: "FieldsEmpty" });
        return;
      }
      const told = await closeOpenVault();
      if (told === false) {
        return;
      }
      const reply = await send(
        { command: "open_vault", args: { path: path.trim(), credential: { kind: "passphrase", text: secret } } },
        "session_view",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setSecret("");
      setOpenPath(path.trim());
      setSession(reply.value);
      setNotice({ kind: "done", text: `Opened ${path.trim()}. ${told ?? ""}`.trim() });
      onNavigate("library");
      await reload();
    });
  };

  const use = (entry: VaultEntry) => {
    setPath(entry.path);
    document.getElementById("library-passphrase")?.focus();
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Library
        </h1>
        <span className={session === undefined ? "status status-pending" : "status status-pass"}>
          {session === undefined ? "No vault open" : "A vault is open"}
        </span>
      </header>
      <p className="summary">
        The client vaults on this computer. One vault is open at a time: opening another closes the open one first and keeps its
        automatic local snapshot. The list holds only each vault&apos;s folder, name and last-opened time.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-labelledby="library-list-title">
          <div className="pane-body">
            <h2 id="library-list-title">
              Clients <span className="count">{entries.length}</span>
            </h2>
            {entries.length === 0 ? <p className="pane-empty">No vault has been opened or created on this computer yet.</p> : null}
          </div>
          {entries.length === 0 ? null : (
            <table aria-labelledby="library-list-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Folder</th>
                  <th scope="col">Last opened</th>
                  <th scope="col">Choose</th>
                </tr>
              </thead>
              <tbody>
                {entries.map((entry, index) => (
                  <tr key={entry.path} className={entry.path === path ? "row-current" : undefined}>
                    <th scope="row">{entry.name}</th>
                    <td className="name">{entry.path}</td>
                    <td>{entry.last_opened}</td>
                    <td>
                      <button type="button" id={`library-use-${index}`} onClick={() => use(entry)}>
                        Use this folder
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="Open a client vault">
          <form className="pane-body" onSubmit={onOpen} aria-labelledby="library-open-title">
            <h2 id="library-open-title">Open a client</h2>
            <div className="fields">
              <label>
                Vault folder
                <input
                  id="library-path"
                  value={path}
                  onChange={(event) => setPath(event.target.value)}
                  placeholder="/Users/you/Books/MyBooks.aurion"
                  autoComplete="off"
                />
              </label>
              <label>
                Passphrase
                <input
                  id="library-passphrase"
                  type="password"
                  value={secret}
                  onChange={(event) => setSecret(event.target.value)}
                  autoComplete="off"
                />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy}>
                {session === undefined ? "Open client" : "Close this vault and open client"} <kbd>Enter</kbd>
              </button>
              {session !== undefined ? (
                <button type="button" id="library-close" onClick={onClose} disabled={busy}>
                  Close this vault
                </button>
              ) : null}
            </div>
            <p className="hint">A new client vault is made on the Create vault screen, after the open vault is closed.</p>
          </form>
        </aside>
      </div>
    </main>
  );
}
