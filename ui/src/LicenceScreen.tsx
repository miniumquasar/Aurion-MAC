import { useCallback, useEffect, useRef, useState } from "react";
import type { ChangeEvent, FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { LicenceView } from "./generated/LicenceView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const STATES: Record<string, string> = {
  unlicensed: "Unlicensed; each vault has a 30-day trial",
  not_started: "Licensed from a later date",
  active: "Licensed",
  grace: "Term ended; the books stay writable until the grace ends",
  read_only: "Term and grace ended; the books are read-only",
};

// The licence of this installation (plan section 35, H2). A key, or a revocation, is typed or
// read from the file it came in; the kernel checks its signature against the keys compiled into
// this version and keeps it in the application data folder, never in a client's vault. When a
// term and its grace have passed, reading, export, backup, restore and licence entry stay open.
export function LicenceScreen({ active, titleId }: ScreenProps) {
  const [view, setView] = useState<LicenceView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [text, setText] = useState("");
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "licence_status", args: {} }, "licence");
    if (reply.ok) {
      setView(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const readFile = (event: ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (file !== undefined) {
      void file.text().then(setText);
    }
  };

  const enter = (event: FormEvent) => {
    event.preventDefault();
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    void (async () => {
      try {
        const reply = await send({ command: "enter_licence", args: { text } }, "licence");
        if (!reply.ok) {
          setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
          return;
        }
        setView(reply.value);
        setText("");
        setNotice({ kind: "done", text: "The key was checked and kept." });
      } finally {
        inFlight.current = false;
      }
    })();
  };

  return (
    <main className="screen" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Licence
        </h1>
      </header>
      <p className="summary">
        The licence belongs to this installation, not to a client's books. A licence never changes who may do what in a
        vault.
      </p>
      <Notices notice={notice} />

      {view !== undefined && (
        <dl className="facts" aria-label="This installation">
          <dt>State</dt>
          <dd>{STATES[view.state] ?? view.state}</dd>
          <dt>Holder</dt>
          <dd>{view.holder ?? "None"}</dd>
          <dt>Term</dt>
          <dd>{view.term_start && view.term_end ? `${view.term_start} to ${view.term_end}` : "None"}</dd>
          <dt>Writable until</dt>
          <dd>{view.grace_until ?? "30 days from each vault's creation, while no licence is in its term"}</dd>
          <dt>Serial</dt>
          <dd>{view.serial ?? "None"}</dd>
          <dt>Installation code</dt>
          <dd>
            <code>{view.installation_code}</code>
          </dd>
          {view.clock_behind && (
            <>
              <dt>Clock</dt>
              <dd>This computer's clock reads earlier than a day already seen; the later day counts.</dd>
            </>
          )}
        </dl>
      )}

      <form className="panel" onSubmit={enter} aria-label="Enter a licence">
        <div className="fields">
          <label className="wide">
            Licence key or revocation
            <textarea value={text} onChange={(event) => setText(event.target.value)} rows={4} spellCheck={false} required />
          </label>
        </div>
        <div className="fields">
          <label>
            Or read it from its file
            <input type="file" accept=".txt,.key,.aurlic" onChange={readFile} />
          </label>
        </div>
        <div className="actions">
          <button type="submit" className="primary">
            Enter key
          </button>
        </div>
      </form>
    </main>
  );
}
