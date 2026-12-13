import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { CommandArgs } from "./generated/CommandArgs";
import type { ContactRecord } from "./generated/ContactRecord";
import type { PreviewRecord } from "./generated/PreviewRecord";
import type { SealedKind } from "./generated/SealedKind";
import type { SealedLedgerView } from "./generated/SealedLedgerView";
import type { TaxCodeRecord } from "./generated/TaxCodeRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const KIND_LABEL: Record<SealedKind, string> = { invoice: "Invoice", credit_note: "Credit note" };

// What a received file becomes: a credit note for a credit note, a bill for an invoice.
const documentNoun = (kind: SealedKind) => (kind === "credit_note" ? "credit note" : "bill");

// The row on screen: a seal sent (by document id) or a file received (by its hash).
type Chosen = { kind: "sealed"; id: string } | { kind: "received"; id: string } | undefined;

// A bill previewed, with the key its post uses: each preview makes a new key.
type Preview = { draftId: string; record: PreviewRecord; postKey: string };

type ReceiveForm = { path: string; contactId: string; accountId: string; taxCodeId: string };

const BLANK_RECEIVE: ReceiveForm = { path: "", contactId: "", accountId: "", taxCodeId: "" };

const onEnter = (act: () => void) => (event: KeyboardEvent) => {
  if (event.key === "Enter") {
    event.preventDefault();
    act();
  }
};

// The Sealed ledger screen: posted sales documents sealed into files for the
// buyer, and sealed files from suppliers read in as purchase bill drafts.
// Nothing posts until a person presses Post the bill; every figure, total and
// hash is the kernel's text, and every count is a list's length.
export function SealedLedgerScreen({ active, titleId }: ScreenProps) {
  const [view, setView] = useState<SealedLedgerView | undefined>(undefined);
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [codes, setCodes] = useState<TaxCodeRecord[]>([]);
  const [chosen, setChosen] = useState<Chosen>(undefined);
  const [preview, setPreview] = useState<Preview | undefined>(undefined);
  const [exportTo, setExportTo] = useState("");
  const [sealId, setSealId] = useState("");
  const [sealTo, setSealTo] = useState("");
  const [receive, setReceive] = useState<ReceiveForm>(BLANK_RECEIVE);
  const [ackPath, setAckPath] = useState("");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Count the view and the list requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  const listed = useRef(0);

  const refuse = (reply: { code: string; detail?: string }) => setNotice({ kind: "refused", code: reply.code, detail: reply.detail });

  const load = useCallback(async () => {
    const turn = asked.current + 1;
    asked.current = turn;
    const listTurn = listed.current + 1;
    listed.current = listTurn;
    const [ledger, contactReply, accountReply, codeReply] = await Promise.all([
      send({ command: "sealed_ledger", args: {} }, "sealed_ledger"),
      send({ command: "list_contacts", args: {} }, "contact_list"),
      send({ command: "list_accounts", args: {} }, "account_list"),
      send({ command: "list_tax_codes", args: {} }, "tax_code_list"),
    ]);
    if (listTurn === listed.current) {
      for (const reply of [contactReply, accountReply, codeReply]) {
        if (!reply.ok) {
          setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        }
      }
      if (contactReply.ok) {
        setContacts(contactReply.value.filter((contact) => contact.state === "active"));
      }
      if (accountReply.ok) {
        setAccounts(accountReply.value.filter((account) => account.active && account.flags.every((flag) => !flag.startsWith("control_"))));
      }
      if (codeReply.ok) {
        setCodes(codeReply.value.filter((code) => code.state === "active"));
      }
    }
    if (turn !== asked.current) {
      return;
    }
    if (!ledger.ok) {
      setNotice({ kind: "refused", code: ledger.code, detail: ledger.detail });
      return;
    }
    setView(ledger.value);
  }, []);

  useEffect(() => {
    if (active) {
      void load();
    }
  }, [active, load]);

  // One call at a time: the ref, not the state, is the guard.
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

  // A command that answers with the ledger: its view overtakes one still being read.
  const write = (request: CommandArgs, done: (next: SealedLedgerView) => string) =>
    guarded(async () => {
      asked.current += 1;
      const reply = await send(request, "sealed_ledger");
      if (!reply.ok) {
        refuse(reply);
        return;
      }
      setView(reply.value);
      setNotice({ kind: "done", text: done(reply.value) });
    });

  const sealed = view?.sealed ?? [];
  const received = view?.received ?? [];
  const sealable = view?.sealable ?? [];
  const seal = chosen?.kind === "sealed" ? sealed.find((record) => record.document_id === chosen.id) : undefined;
  const receipt = chosen?.kind === "received" ? received.find((record) => record.sha256 === chosen.id) : undefined;
  const shown = preview !== undefined && receipt !== undefined && preview.draftId === receipt.draft_id ? preview : undefined;
  const waiting = sealed.filter((record) => record.acknowledgement === null).length;
  const unposted = received.filter((record) => !record.draft_posted).length;
  const receiveIncomplete = receive.path.trim() === "" || receive.contactId === "" || receive.accountId === "" || receive.taxCodeId === "";

  const choose = (next: Chosen) => {
    setChosen(next);
    setPreview(undefined);
    setExportTo("");
  };

  const exportAgain = (event: FormEvent) => {
    event.preventDefault();
    const to = exportTo.trim();
    if (seal === undefined || to === "") {
      return;
    }
    const { reference } = seal.document;
    void write({ command: "export_sealed", args: { file: "document", id: seal.document_id, save_to: to } }, () => {
      setExportTo("");
      return `Wrote the sealed file of ${reference} to ${to} again, byte for byte.`;
    });
  };

  const exportAcknowledgement = (event: FormEvent) => {
    event.preventDefault();
    const to = exportTo.trim();
    if (receipt === undefined || to === "") {
      return;
    }
    const { reference, seller } = receipt.document;
    void write({ command: "export_sealed", args: { file: "acknowledgement", id: receipt.sha256, save_to: to } }, () => {
      setExportTo("");
      return `Wrote the acknowledgement of ${reference} to ${to}. Send it to ${seller}.`;
    });
  };

  const sealOne = (event: FormEvent) => {
    event.preventDefault();
    const to = sealTo.trim();
    const item = sealable.find((candidate) => candidate.document_id === sealId);
    if (item === undefined || to === "") {
      return;
    }
    const { reference, buyer } = item.document;
    void write({ command: "export_sealed", args: { file: "document", id: item.document_id, save_to: to } }, () => {
      setSealId("");
      setSealTo("");
      return `Sealed ${reference} and wrote it to ${to}. Send the file to ${buyer}.`;
    });
  };

  const receiveOne = (event: FormEvent) => {
    event.preventDefault();
    if (receiveIncomplete) {
      return;
    }
    void write(
      {
        command: "receive_sealed",
        args: { path: receive.path.trim(), contact_id: receive.contactId, account_id: receive.accountId, tax_code_id: receive.taxCodeId },
      },
      (next) => {
        setReceive(BLANK_RECEIVE);
        const made = next.received[0];
        if (made === undefined) {
          return "Received the sealed file. Nothing is posted.";
        }
        choose({ kind: "received", id: made.sha256 });
        return `Received ${made.document.reference} from ${made.document.seller} as ${documentNoun(made.document.kind)} draft ${made.draft_id}. Nothing is posted until a person posts it.`;
      },
    );
  };

  const acknowledge = (event: FormEvent) => {
    event.preventDefault();
    const path = ackPath.trim();
    if (path === "") {
      return;
    }
    void write({ command: "acknowledge_sealed", args: { path } }, () => {
      setAckPath("");
      return `Read in the acknowledgement from ${path}.`;
    });
  };

  const previewBill = () => {
    if (receipt === undefined) {
      return;
    }
    const draftId = receipt.draft_id;
    const noun = documentNoun(receipt.document.kind);
    void guarded(async () => {
      const reply = await send({ command: "preview_document", args: { draft_id: draftId } }, "document_preview");
      if (!reply.ok) {
        setPreview(undefined);
        refuse(reply);
        return;
      }
      setPreview({ draftId, record: reply.value, postKey: crypto.randomUUID() });
      setNotice({
        kind: "done",
        text: `Preview of ${noun} draft ${draftId}: net ${reply.value.net_total}, tax ${reply.value.tax_total}, gross ${reply.value.gross_total}. Nothing is posted yet.`,
      });
    });
  };

  const postBill = () => {
    if (shown === undefined || receipt === undefined) {
      return;
    }
    const { draftId, postKey } = shown;
    const noun = documentNoun(receipt.document.kind);
    void guarded(async () => {
      const reply = await send({ command: "post_document", args: { draft_id: draftId, idempotency_key: postKey } }, "commit_receipt");
      if (!reply.ok) {
        refuse(reply);
        return;
      }
      const commit = reply.value;
      const number = `${commit.journal_code}-${commit.number_prefix === undefined ? "" : `${commit.number_prefix}-`}${commit.number}`;
      setPreview(undefined);
      setNotice({
        kind: "done",
        text: `Posted the ${noun} as ${number}.${commit.replayed ? " This was a repeat of an earlier post; nothing new was written." : ""}`,
      });
      await load();
    });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Sealed ledger
        </h1>
      </header>
      <p className="summary">
        Sealed sales documents sent to buyers as files, and sealed files received. Nothing posts until a person posts it.
      </p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label="Sealed ledger">
          <div className="stat">
            <dt>Entity</dt>
            <dd className="stat-words">{view.entity_name}</dd>
          </div>
          <div className="stat">
            <dt>Sealed and sent</dt>
            <dd>{sealed.length}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Waiting</dt>
            <dd>{waiting}</dd>
          </div>
          <div className="stat">
            <dt>Received</dt>
            <dd>{received.length}</dd>
          </div>
          <div className="stat">
            <dt>Drafts not posted</dt>
            <dd>{unposted}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-label="Sealed and received files">
          <div className="pane-body">
            <h2 id="sealed-sent-title">
              Sealed and sent <span className="count">{sealed.length}</span>
            </h2>
            {view !== undefined && sealed.length === 0 ? <p className="pane-empty">Nothing sealed yet. Seal a posted sales document in the form.</p> : null}
          </div>
          {sealed.length === 0 ? null : (
            <table aria-labelledby="sealed-sent-title">
              <thead>
                <tr>
                  <th scope="col">Document</th>
                  <th scope="col">Kind</th>
                  <th scope="col">Date</th>
                  <th scope="col">Buyer</th>
                  <th scope="col" className="amount">
                    Gross
                  </th>
                  <th scope="col">Status</th>
                </tr>
              </thead>
              <tbody>
                {sealed.map((record) => (
                  <tr
                    key={record.document_id}
                    tabIndex={0}
                    className={record === seal ? "row-action row-current" : "row-action"}
                    aria-label={`${record.document.reference} to ${record.document.buyer}, ${record.acknowledgement === null ? "waiting" : "acknowledged"}. Press Enter to see its seal.`}
                    onClick={() => choose({ kind: "sealed", id: record.document_id })}
                    onKeyDown={onEnter(() => choose({ kind: "sealed", id: record.document_id }))}
                  >
                    <th scope="row">{record.document.reference}</th>
                    <td>{KIND_LABEL[record.document.kind]}</td>
                    <td>{record.document.date}</td>
                    <td>{record.document.buyer}</td>
                    <td className="amount">{record.document.gross_total}</td>
                    <td>
                      {record.acknowledgement === null ? (
                        <span className="status status-pending">Waiting</span>
                      ) : (
                        <span className="status status-pass">Acknowledged</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}

          <div className="pane-body">
            <h2 id="sealed-received-title">
              Received <span className="count">{received.length}</span>
            </h2>
            {view !== undefined && received.length === 0 ? <p className="pane-empty">No sealed file received yet. Receive one in the form.</p> : null}
          </div>
          {received.length === 0 ? null : (
            <table aria-labelledby="sealed-received-title">
              <thead>
                <tr>
                  <th scope="col">Document</th>
                  <th scope="col">Kind</th>
                  <th scope="col">Date</th>
                  <th scope="col">Seller</th>
                  <th scope="col" className="amount">
                    Gross
                  </th>
                  <th scope="col">Draft</th>
                  <th scope="col">Status</th>
                </tr>
              </thead>
              <tbody>
                {received.map((record) => (
                  <tr
                    key={record.sha256}
                    tabIndex={0}
                    className={record === receipt ? "row-action row-current" : "row-action"}
                    aria-label={`${record.document.reference} from ${record.document.seller}, ${documentNoun(record.document.kind)} draft ${record.draft_id}, ${record.draft_posted ? "posted" : "not posted"}. Press Enter to see it.`}
                    onClick={() => choose({ kind: "received", id: record.sha256 })}
                    onKeyDown={onEnter(() => choose({ kind: "received", id: record.sha256 }))}
                  >
                    <th scope="row">{record.document.reference}</th>
                    <td>{KIND_LABEL[record.document.kind]}</td>
                    <td>{record.document.date}</td>
                    <td>{record.document.seller}</td>
                    <td className="amount">{record.document.gross_total}</td>
                    <td>{record.draft_id}</td>
                    <td>
                      {record.draft_posted ? (
                        <span className="status status-pass">Posted</span>
                      ) : (
                        <span className="status status-pending">Not posted</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="Seal, receive and acknowledge">
          {seal !== undefined ? (
            <form className="pane-body" onSubmit={exportAgain} aria-labelledby="sealed-chosen-title">
              <h2 id="sealed-chosen-title">
                {seal.document.reference}, {KIND_LABEL[seal.document.kind]}
              </h2>
              <dl className="facts">
                <dt>Buyer</dt>
                <dd>{seal.document.buyer}</dd>
                <dt>Gross</dt>
                <dd>
                  {seal.document.gross_total} {seal.document.currency}
                </dd>
                <dt>SHA-256</dt>
                <dd className="name">{seal.sha256}</dd>
                <dt>Sealed</dt>
                <dd>
                  {seal.sealed_at} by {seal.sealed_by}
                </dd>
                <dt>Acknowledged</dt>
                <dd>
                  {seal.acknowledgement === null
                    ? "Not yet"
                    : `Received by ${seal.acknowledgement.buyer} at ${seal.acknowledgement.received_at}; read in by ${seal.acknowledgement.imported_by} at ${seal.acknowledgement.imported_at}`}
                </dd>
              </dl>
              <div className="fields">
                <label className="wide">
                  Export again to
                  <input value={exportTo} onChange={(event) => setExportTo(event.target.value)} autoComplete="off" required />
                </label>
              </div>
              <p className="hint">A path that does not exist yet. The file is the same, byte for byte, and nothing is recorded.</p>
              <div className="actions">
                <button type="submit" disabled={busy || exportTo.trim() === ""}>
                  Export again
                </button>
              </div>
            </form>
          ) : receipt !== undefined ? (
            <>
              <div className="pane-body">
                <h2 id="sealed-lines-title">
                  {receipt.document.reference} from {receipt.document.seller}
                </h2>
              </div>
              <table aria-labelledby="sealed-lines-title">
                <thead>
                  <tr>
                    <th scope="col">Account</th>
                    <th scope="col">Description</th>
                    <th scope="col" className="amount">
                      Net
                    </th>
                    <th scope="col" className="amount">
                      Tax
                    </th>
                    <th scope="col" className="amount">
                      Gross
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {receipt.document.lines.map((line, index) => (
                    <tr key={`line-${index}`}>
                      <th scope="row">{line.account}</th>
                      <td>{line.description}</td>
                      <td className="amount">{line.net}</td>
                      <td className="amount">{line.tax}</td>
                      <td className="amount">{line.gross}</td>
                    </tr>
                  ))}
                  <tr key="total" className="total-line">
                    <th scope="row" colSpan={2}>
                      Total ({receipt.document.currency})
                    </th>
                    <td className="amount">{receipt.document.net_total}</td>
                    <td className="amount">{receipt.document.tax_total}</td>
                    <td className="amount">{receipt.document.gross_total}</td>
                  </tr>
                </tbody>
              </table>
              <form className="pane-body" onSubmit={exportAcknowledgement} aria-labelledby="sealed-lines-title">
                <dl className="facts">
                  <dt>SHA-256</dt>
                  <dd className="name">{receipt.sha256}</dd>
                  <dt>Received</dt>
                  <dd>
                    {receipt.received_at} by {receipt.received_by}
                  </dd>
                  <dt>Bill draft</dt>
                  <dd>
                    {receipt.draft_id}, {receipt.draft_posted ? "posted" : "not posted"}
                  </dd>
                  {shown === undefined ? null : (
                    <>
                      <dt>Bill as previewed</dt>
                      <dd>
                        Net {shown.record.net_total}, tax {shown.record.tax_total}, gross {shown.record.gross_total}
                      </dd>
                    </>
                  )}
                </dl>
                {receipt.draft_posted ? null : (
                  <>
                    <p className="hint">The Supplier bill screen cannot open a saved draft: preview the bill here, then post it.</p>
                    <div className="actions">
                      <button type="button" onClick={previewBill} disabled={busy}>
                        Preview the bill
                      </button>
                      <button type="button" className="primary" onClick={postBill} disabled={busy || shown === undefined}>
                        Post the bill
                      </button>
                    </div>
                  </>
                )}
                <div className="fields">
                  <label className="wide">
                    Export acknowledgement to
                    <input value={exportTo} onChange={(event) => setExportTo(event.target.value)} autoComplete="off" required />
                  </label>
                </div>
                <div className="actions">
                  <button type="submit" disabled={busy || exportTo.trim() === ""}>
                    Export acknowledgement
                  </button>
                </div>
              </form>
            </>
          ) : (
            <div className="pane-body">
              <h2>Chosen file</h2>
              <p className="pane-empty">Choose a row to see its seal, its lines and what can be done with it.</p>
            </div>
          )}

          <form className="pane-body" onSubmit={sealOne} aria-labelledby="sealed-seal-title">
            <h2 id="sealed-seal-title">Seal and export</h2>
            <div className="fields">
              <label className="wide">
                Document
                <select value={sealId} onChange={(event) => setSealId(event.target.value)} required>
                  <option value="">Choose a posted sales document</option>
                  {sealable.map((item) => (
                    <option key={item.document_id} value={item.document_id}>
                      {item.document.reference}, {item.document.buyer}, {item.document.gross_total} {item.document.currency}
                    </option>
                  ))}
                </select>
              </label>
              <label className="wide">
                Save to
                <input value={sealTo} onChange={(event) => setSealTo(event.target.value)} autoComplete="off" required />
              </label>
            </div>
            {view !== undefined && sealable.length === 0 ? <p className="hint">No posted sales invoice or credit note is waiting to be sealed.</p> : null}
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || sealId === "" || sealTo.trim() === ""}>
                Seal and export
              </button>
            </div>
          </form>

          <form className="pane-body" onSubmit={receiveOne} aria-labelledby="sealed-receive-title">
            <h2 id="sealed-receive-title">Receive a sealed file</h2>
            <div className="fields">
              <label className="wide">
                Sealed file
                <input value={receive.path} onChange={(event) => setReceive({ ...receive, path: event.target.value })} autoComplete="off" required />
              </label>
              <label className="wide">
                Supplier
                <select value={receive.contactId} onChange={(event) => setReceive({ ...receive, contactId: event.target.value })} required>
                  <option value="">Choose a contact</option>
                  {contacts.map((contact) => (
                    <option key={contact.contact_id} value={contact.contact_id}>
                      {contact.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="wide">
                Account
                <select value={receive.accountId} onChange={(event) => setReceive({ ...receive, accountId: event.target.value })} required>
                  <option value="">Choose an account</option>
                  {accounts.map((account) => (
                    <option key={account.account_id} value={account.account_id}>
                      {account.code} {account.name}
                    </option>
                  ))}
                </select>
              </label>
              <label className="wide">
                Tax code
                <select value={receive.taxCodeId} onChange={(event) => setReceive({ ...receive, taxCodeId: event.target.value })} required>
                  <option value="">Choose a tax code</option>
                  {codes.map((code) => (
                    <option key={code.tax_code_id} value={code.tax_code_id}>
                      {code.name} ({code.rate})
                    </option>
                  ))}
                </select>
              </label>
            </div>
            <p className="hint">Every line of the bill draft takes this account and tax code. The draft is not posted.</p>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || receiveIncomplete}>
                Receive as a bill draft
              </button>
            </div>
          </form>

          <form className="pane-body" onSubmit={acknowledge} aria-labelledby="sealed-acknowledge-title">
            <h2 id="sealed-acknowledge-title">Acknowledge</h2>
            <div className="fields">
              <label className="wide">
                Acknowledgement file
                <input value={ackPath} onChange={(event) => setAckPath(event.target.value)} autoComplete="off" required />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy || ackPath.trim() === ""}>
                Read the acknowledgement
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
