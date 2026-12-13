import { useRef, useState } from "react";
import type { FormEvent } from "react";

import type { Screen, ScreenProps } from "./App";
import { AirGapPanel } from "./AirGapPanel";
import { send } from "./channel";
import { closeText } from "./closeText";
import type { BackupReceiptView } from "./generated/BackupReceiptView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { setOpenPath, setPendingRestore, setSession, useAppState } from "./session";

type Kind = "passphrase" | "recovery_key";

type VaultProps = ScreenProps & { onNavigate: (screen: Screen) => void };

// The Backup and restore screen. A backup is one file with the vault's
// members, still encrypted. A restore never replaces a vault in place: it
// unpacks into a staging folder beside the destination, runs the checks on
// the copy and waits. Accepting it, as the Owner, keeps the old vault under
// its replaced name and puts the copy in its place. Nothing is deleted.
export function VaultScreen({ active, titleId, onNavigate }: VaultProps) {
  const { session, pendingRestore } = useAppState();
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [folder, setFolder] = useState("");
  const [receipt, setReceipt] = useState<BackupReceiptView | undefined>(undefined);
  const [backupFile, setBackupFile] = useState("");
  const [destination, setDestination] = useState("");
  const [kind, setKind] = useState<Kind>("passphrase");
  const [secret, setSecret] = useState("");
  const [livePassphrase, setLivePassphrase] = useState("");
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const refuse = (code: string, detail?: string) => setNotice({ kind: "refused", code, detail });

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

  const backUp = (event: FormEvent) => {
    event.preventDefault();
    void guarded(async () => {
      if (folder.trim() === "") {
        refuse("FieldsEmpty");
        return;
      }
      const reply = await send({ command: "backup_vault", args: { target: folder.trim() } }, "backup_receipt");
      if (!reply.ok) {
        refuse(reply.code, reply.detail);
        return;
      }
      setReceipt(reply.value);
      const problems =
        reply.value.attachment_problems === 0
          ? ""
          : ` ${reply.value.attachment_problems} attached file${reply.value.attachment_problems === 1 ? " is" : "s are"} missing or damaged in the vault; the backup carries what the vault held.`;
      setNotice({ kind: "done", text: `Backup written to ${reply.value.path}.${problems}` });
    });
  };

  const closeVault = () =>
    void guarded(async () => {
      const reply = await send({ command: "close_vault", args: {} }, "close_report");
      if (!reply.ok) {
        refuse(reply.code, reply.detail);
        return;
      }
      setSession(undefined);
      setPendingRestore(undefined);
      setReceipt(undefined);
      setNotice({ kind: "done", text: closeText(reply.value) });
      onNavigate("open_vault");
    });

  const restore = (event: FormEvent) => {
    event.preventDefault();
    void guarded(async () => {
      if (backupFile.trim() === "" || destination.trim() === "" || secret === "") {
        refuse("FieldsEmpty");
        return;
      }
      const reply = await send(
        {
          command: "restore_vault",
          args: { backup: backupFile.trim(), destination: destination.trim(), credential: { kind, text: secret } },
        },
        "restore_result",
      );
      if (!reply.ok) {
        refuse(reply.code, reply.detail);
        return;
      }
      setSecret("");
      setPendingRestore(reply.value);
      // The window now works in the restored copy, so that it can be looked at before it is accepted.
      setSession(reply.value.session);
      setNotice({
        kind: "done",
        text: `The backup is restored into ${reply.value.staging_path}. Look at the books, then accept the restore.`,
      });
    });
  };

  const accept = () =>
    void guarded(async () => {
      const reply = await send(
        { command: "accept_restore", args: { live_passphrase: livePassphrase === "" ? undefined : livePassphrase } },
        "replace_receipt",
      );
      setLivePassphrase("");
      if (!reply.ok) {
        refuse(reply.code, reply.detail);
        return;
      }
      const kept = reply.value.replaced_path === undefined ? "" : ` The old vault is kept as ${reply.value.replaced_path}.`;
      setPendingRestore(undefined);
      setSession(undefined);
      setOpenPath(reply.value.destination);
      setNotice({ kind: "done", text: `The restore is accepted: ${reply.value.destination}.${kept} Open it to go on.` });
      onNavigate("open_vault");
    });

  const onCopy = pendingRestore !== undefined && session?.session_id === pendingRestore.session.session_id;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Backup and restore
        </h1>
        <span className={pendingRestore !== undefined ? "status status-pending" : session === undefined ? "status status-pending" : "status status-pass"}>
          {pendingRestore !== undefined ? "Restore not yet accepted" : session === undefined ? "No vault open" : "Vault open"}
        </span>
      </header>
      <Notices notice={notice} />
      {session === undefined ? null : <AirGapPanel />}

      <div className="workbench">
        <section className="pane" aria-labelledby="backup-title">
          {session === undefined ? (
            <div className="pane-body">
              <h2 id="backup-title">Backup</h2>
              <p className="pane-empty">Open a vault to back it up.</p>
            </div>
          ) : (
            <form className="pane-body" onSubmit={backUp} aria-label="Back up the open vault">
              <h2 id="backup-title">Backup</h2>
              <p className="summary">
                The backup file is named after the vault and the time. It may go to a network share or a sync folder: it stays
                encrypted.
              </p>
              <div className="fields">
                <label>
                  Folder for the backup file
                  <input
                    value={folder}
                    onChange={(event) => setFolder(event.target.value)}
                    placeholder="/Users/you/Backups"
                    autoComplete="off"
                  />
                </label>
              </div>
              <div className="actions">
                <button type="submit" className="primary" disabled={busy}>
                  Back up <kbd>Enter</kbd>
                </button>
                <button type="button" onClick={closeVault} disabled={busy}>
                  Close vault
                </button>
              </div>
              {receipt !== undefined && (
                <dl className="facts">
                  <dt>File</dt>
                  <dd>{receipt.path}</dd>
                  <dt>Manifest hash</dt>
                  <dd className="name">{receipt.manifest_sha256}</dd>
                </dl>
              )}
            </form>
          )}
        </section>

        <aside className="pane pane-detail" aria-labelledby="restore-title">
          <form className="pane-body" onSubmit={restore} aria-label="Restore a backup">
            <h2 id="restore-title">Restore</h2>
            <p className="summary">
              To replace a vault that is open, close it first. The restored copy goes into a staging folder beside the
              destination and nothing else is touched.
            </p>
            <div className="fields">
              <label>
                Backup file
                <input
                  value={backupFile}
                  onChange={(event) => setBackupFile(event.target.value)}
                  placeholder="/Users/you/Backups/MyBooks-20301231T235959Z.aurbak"
                  autoComplete="off"
                />
              </label>
              <label>
                Destination: the vault folder to replace, or a new one
                <input
                  value={destination}
                  onChange={(event) => setDestination(event.target.value)}
                  placeholder="/Users/you/Books/MyBooks.aurion"
                  autoComplete="off"
                />
              </label>
            </div>
            <fieldset>
              <legend>Open the copy with</legend>
              <label className="check">
                <input type="radio" name="restore-kind" checked={kind === "passphrase"} onChange={() => setKind("passphrase")} />
                The passphrase
              </label>
              <label className="check">
                <input type="radio" name="restore-kind" checked={kind === "recovery_key"} onChange={() => setKind("recovery_key")} />
                The recovery key
              </label>
            </fieldset>
            <div className="fields">
              <label>
                {kind === "passphrase" ? "Passphrase" : "Recovery key"}
                <input type="password" value={secret} onChange={(event) => setSecret(event.target.value)} autoComplete="off" />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy}>
                Restore <kbd>Enter</kbd>
              </button>
            </div>
          </form>

          {pendingRestore !== undefined && (
            <section className="pane-foot" aria-labelledby="pending-title">
              <h3 id="pending-title">Restored copy, not yet accepted</h3>
              <dl className="facts">
                <dt>Staging folder</dt>
                <dd>{pendingRestore.staging_path}</dd>
                <dt>Destination</dt>
                <dd>{pendingRestore.destination}</dd>
                <dt>Backup file</dt>
                <dd>{pendingRestore.verification.ok ? "Every member matches its hash." : "A member does not match."}</dd>
              </dl>
              <table aria-label="Checks on the copy">
                <thead>
                  <tr>
                    <th scope="col">Check</th>
                    <th scope="col">Result</th>
                  </tr>
                </thead>
                <tbody>
                  {pendingRestore.checks.map((check) => (
                    <tr key={check.name}>
                      <th scope="row">{check.name.replaceAll("_", " ")}</th>
                      <td>{check.outcome === "passed" ? "Passed" : "Not due at this vault's version"}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <p className="summary">
                {onCopy
                  ? "The window is working in the restored copy. Accepting keeps the old vault, if there is one, under its replaced name. A vault already at the destination is replaced only when it holds nothing the backup lacks, and only with the password of one of its own users."
                  : "Open the restored copy to accept it."}
              </p>
              {onCopy && (
                <label>
                  Password of the vault being replaced
                  <input
                    type="password"
                    value={livePassphrase}
                    onChange={(event) => setLivePassphrase(event.target.value)}
                    autoComplete="current-password"
                  />
                </label>
              )}
              <div className="actions">
                <button type="button" className="primary" onClick={accept} disabled={busy || !onCopy}>
                  Accept restore
                </button>
              </div>
            </section>
          )}
        </aside>
      </div>
    </main>
  );
}
