import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { setOpenPath, setSession, useAppState } from "./session";

type Kind = "passphrase" | "recovery_key";

// The Open vault screen: the vault folder and either the passphrase or the
// recovery key. A refusal names what matters: the holder of a vault that is
// open elsewhere, the path rule that fired, a wrong key.
export function OpenVaultScreen({ active, titleId }: ScreenProps) {
  const { openPath } = useAppState();
  const [path, setPath] = useState(openPath);
  const [kind, setKind] = useState<Kind>("passphrase");
  const [secret, setSecret] = useState("");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  // A restore that was accepted offers its destination here.
  useEffect(() => {
    if (openPath !== "") {
      setPath(openPath);
    }
  }, [openPath]);

  const onSubmit = async (event: FormEvent) => {
    event.preventDefault();
    if (inFlight.current) {
      return;
    }
    if (path.trim() === "" || secret === "") {
      setNotice({ kind: "refused", code: "FieldsEmpty" });
      return;
    }
    inFlight.current = true;
    setBusy(true);
    const reply = await send(
      { command: "open_vault", args: { path: path.trim(), credential: { kind, text: secret } } },
      "session_view",
    );
    inFlight.current = false;
    setBusy(false);
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setSecret("");
    setNotice(NO_NOTICE);
    setOpenPath(path.trim());
    setSession(reply.value);
  };

  return (
    <main className="screen" hidden={!active}>
      <h1 id={titleId} tabIndex={-1}>
        Open vault
      </h1>
      <p className="summary">One vault is open at a time, in one window. Open it with its passphrase or its recovery key.</p>
      <Notices notice={notice} />
      <form className="panel" onSubmit={(event) => void onSubmit(event)} aria-label="Open a vault">
        <div className="fields">
          <label>
            Vault folder
            <input
              value={path}
              onChange={(event) => setPath(event.target.value)}
              placeholder="/Users/you/Books/MyBooks.aurion"
              autoComplete="off"
            />
          </label>
        </div>
        <fieldset>
          <legend>Open with</legend>
          <label className="check">
            <input type="radio" name="open-kind" checked={kind === "passphrase"} onChange={() => setKind("passphrase")} />
            The passphrase
          </label>
          <label className="check">
            <input type="radio" name="open-kind" checked={kind === "recovery_key"} onChange={() => setKind("recovery_key")} />
            The recovery key
          </label>
        </fieldset>
        <div className="fields">
          <label>
            {kind === "passphrase" ? "Passphrase" : "Recovery key"}
            <input
              type="password"
              value={secret}
              onChange={(event) => setSecret(event.target.value)}
              autoComplete="off"
            />
          </label>
        </div>
        <div className="actions">
          <button type="submit" className="primary" disabled={busy}>
            Open vault <kbd>Enter</kbd>
          </button>
        </div>
      </form>
    </main>
  );
}
