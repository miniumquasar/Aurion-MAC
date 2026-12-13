import { useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ReturnDraftView } from "./generated/ReturnDraftView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The VAT return draft of a statutory period (S11): the boxes the cartridge's layout shows,
// each with the stored tax components that sum to it, so a box can be drilled to documents.
// "Show" builds the draft and writes nothing; "Prepare" stores it and marks the statutory
// period Prepared (the Owner only). The draft is never submitted from here.
export function ReturnScreen({ active, titleId }: ScreenProps) {
  const [periodId, setPeriodId] = useState("");
  const [draft, setDraft] = useState<ReturnDraftView | undefined>(undefined);
  const [open, setOpen] = useState<string | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const run = (command: "get_return_draft" | "prepare_return") => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    void (async () => {
      try {
        const reply = await send({ command, args: { statutory_period_id: periodId.trim() } }, "return_draft");
        if (!reply.ok) {
          setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
          return;
        }
        setDraft(reply.value);
        setOpen(undefined);
        setNotice({
          kind: "done",
          text:
            command === "prepare_return"
              ? "The return draft was stored and the statutory period is now Prepared."
              : "The draft was built. Nothing was changed.",
        });
      } finally {
        inFlight.current = false;
        setBusy(false);
      }
    })();
  };

  const show = (event: FormEvent) => {
    event.preventDefault();
    run("get_return_draft");
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          VAT return draft
        </h1>
        <label className="page-head-field">
          <span className="visually-hidden">Statutory period number</span>
          <input id="return-period" form="return-form" value={periodId} onChange={(event) => setPeriodId(event.target.value)} inputMode="numeric" autoComplete="off" placeholder="Period number" required />
        </label>
        <span className={draft === undefined ? "status status-pending" : "status status-pass"}>{draft === undefined ? "No draft" : "Draft built"}</span>
      </header>
      <p className="summary">
        Enter the number of a statutory period (see Statutory periods) to build its draft. A box lists the posted components
        that add up to it. The draft is for you to read and key into your tax software; nothing is sent.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-labelledby="return-draft-title">
          <div className="pane-body">
            <h2 id="return-draft-title">
              {draft === undefined ? (
                "Boxes"
              ) : (
                <>
                  {draft.obligation} {draft.period_code}: {draft.start} to {draft.end} <span className="count">{draft.boxes.length}</span>
                </>
              )}
            </h2>
            {draft === undefined ? (
              <p className="pane-empty">Enter a statutory period number and choose Show draft.</p>
            ) : (
              <p className="summary">Layout in force from {draft.layout_valid_from}.</p>
            )}
          </div>
          {draft !== undefined && (
            <table aria-labelledby="return-draft-title">
              <thead>
                <tr>
                  <th scope="col">Box</th>
                  <th scope="col">Meaning</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col">
                    <span className="visually-hidden">Documents</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {draft.boxes.map((entry) => (
                  <tr key={entry.box_id} className={open === entry.box_id ? "row-current" : undefined}>
                    <th scope="row">{entry.box_id}</th>
                    <td>{entry.label}</td>
                    <td className="amount">
                      {entry.value}
                      {entry.direction !== null ? ` (${entry.direction === "pay" ? "to pay" : entry.direction === "nil" ? "nil return" : "repayment"})` : ""}
                    </td>
                    <td>
                      <button
                        type="button"
                        aria-label={`Documents of box ${entry.box_id}`}
                        aria-expanded={open === entry.box_id}
                        onClick={() => setOpen(open === entry.box_id ? undefined : entry.box_id)}
                        disabled={entry.drill.length === 0}
                      >
                        {entry.drill.length} item(s)
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The period and the documents of a box">
          <form id="return-form" className="pane-body" onSubmit={show} aria-labelledby="return-form-title">
            <h2 id="return-form-title">Period</h2>
            {draft === undefined ? (
              <p className="pane-empty">No draft is shown yet.</p>
            ) : (
              <dl className="facts">
                <dt>Obligation</dt>
                <dd>{draft.obligation}</dd>
                <dt>Period</dt>
                <dd>{draft.period_code}</dd>
                <dt>First day</dt>
                <dd>{draft.start}</dd>
                <dt>Last day</dt>
                <dd>{draft.end}</dd>
              </dl>
            )}
            <div className="actions">
              <button type="submit" className="primary" disabled={busy}>
                Show draft
              </button>
              <button type="button" disabled={busy || periodId.trim() === ""} onClick={() => run("prepare_return")}>
                Prepare return
              </button>
            </div>
            {draft !== undefined && draft.omitted.length > 0 && (
              <p className="summary">Not shown (marked unchecked): box {draft.omitted.join(", ")}.</p>
            )}
            {draft?.notes.map((note) => (
              <p key={note} className="summary">
                {note}
              </p>
            ))}
          </form>

          {draft !== undefined && open !== undefined && (
            <div className="pane-foot">
              <h2>Documents of box {open}</h2>
              <table aria-label={`Documents of box ${open}`}>
                <thead>
                  <tr>
                    <th scope="col">Document</th>
                    <th scope="col">Line</th>
                    <th scope="col" className="amount">
                      Base
                    </th>
                    <th scope="col" className="amount">
                      Tax
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {draft.boxes
                    .find((entry) => entry.box_id === open)
                    ?.drill.map((part) => (
                      <tr key={`${part.document_id}-${part.line_index}-${part.component_id}`}>
                        <th scope="row">{part.document_id}</th>
                        <td>{part.line_index + 1}</td>
                        <td className="amount">{part.base}</td>
                        <td className="amount">{part.tax}</td>
                      </tr>
                    ))}
                </tbody>
              </table>
            </div>
          )}
        </aside>
      </div>
    </main>
  );
}
