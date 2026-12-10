import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AttachmentRecord } from "./generated/AttachmentRecord";
import type { BlobCheckView } from "./generated/BlobCheckView";
import type { DocumentRecord } from "./generated/DocumentRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { useAppState } from "./session";

type Kind = "document" | "draft";

// The Attachments screen: files kept encrypted inside the vault and linked to a posted document or
// to a draft. A file is named by a keyed hash, so the same file attached twice is stored once and
// a changed or missing file is found by the check below. Nothing is repaired here; a missing or
// damaged file is reported and the books are restored from a backup. Only the Owner removes files
// that no document uses.
export function AttachmentsScreen({ active, titleId }: ScreenProps) {
  const { session } = useAppState();
  const isOwner = session?.role === "owner";
  const [kind, setKind] = useState<Kind>("document");
  const [documents, setDocuments] = useState<DocumentRecord[]>([]);
  const [documentId, setDocumentId] = useState("");
  const [draftId, setDraftId] = useState("");
  const [links, setLinks] = useState<AttachmentRecord[]>([]);
  const [filePath, setFilePath] = useState("");
  const [saveTo, setSaveTo] = useState<Record<string, string>>({});
  const [check, setCheck] = useState<BlobCheckView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const targetId = kind === "document" ? documentId : draftId.trim();

  const refuse = (code: string, detail?: string) => setNotice({ kind: "refused", code, detail });

  const loadDocuments = useCallback(async () => {
    const reply = await send({ command: "list_documents", args: {} }, "document_list");
    if (reply.ok) {
      setDocuments(reply.value);
    } else {
      refuse(reply.code, reply.detail);
    }
  }, []);

  const loadLinks = useCallback(async () => {
    if (targetId === "") {
      setLinks([]);
      return;
    }
    const reply = await send({ command: "list_attachments", args: { target_kind: kind, target_id: targetId } }, "attachment_list");
    if (reply.ok) {
      setLinks(reply.value);
    } else {
      setLinks([]);
      refuse(reply.code, reply.detail);
    }
  }, [kind, targetId]);

  useEffect(() => {
    if (active) {
      void loadDocuments();
    }
  }, [active, loadDocuments]);

  useEffect(() => {
    if (active) {
      void loadLinks();
    }
  }, [active, loadLinks]);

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

  const attach = (event: FormEvent) => {
    event.preventDefault();
    void guarded(async () => {
      if (targetId === "" || filePath.trim() === "") {
        refuse("FieldsEmpty");
        return;
      }
      const reply = await send(
        { command: "attach_file", args: { target_kind: kind, target_id: targetId, path: filePath.trim() } },
        "attachment",
      );
      if (!reply.ok) {
        refuse(reply.code, reply.detail);
        return;
      }
      setFilePath("");
      setNotice({ kind: "done", text: `Attached ${reply.value.file_name} (${reply.value.byte_size} bytes), encrypted inside the vault.` });
      await loadLinks();
      document.getElementById("attachments-path")?.focus();
    });
  };

  const open = (link: AttachmentRecord) =>
    void guarded(async () => {
      const target = (saveTo[link.attachment_id] ?? "").trim();
      if (target === "") {
        refuse("FieldsEmpty");
        return;
      }
      const reply = await send(
        { command: "open_attachment", args: { attachment_id: link.attachment_id, save_to: target } },
        "opened_attachment",
      );
      if (!reply.ok) {
        refuse(reply.code, reply.detail);
        return;
      }
      setNotice({ kind: "done", text: `Verified ${reply.value.file_name} and saved a copy to ${reply.value.saved_to}.` });
    });

  const verify = () =>
    void guarded(async () => {
      const reply = await send({ command: "check_attachments", args: {} }, "blob_check");
      if (!reply.ok) {
        refuse(reply.code, reply.detail);
        return;
      }
      setCheck(reply.value);
      const bad = reply.value.missing.length + reply.value.damaged.length + reply.value.unreferenced.length;
      setNotice(
        bad === 0
          ? { kind: "done", text: `All ${reply.value.present} attached files verify.` }
          : {
              kind: "done",
              text: `${reply.value.present} verify; ${reply.value.missing.length} missing, ${reply.value.damaged.length} damaged, ${reply.value.unreferenced.length} no document uses.`,
            },
      );
    });

  const clean = () =>
    void guarded(async () => {
      const reply = await send({ command: "clean_unreferenced_blobs", args: {} }, "blob_removal");
      if (!reply.ok) {
        refuse(reply.code, reply.detail);
        return;
      }
      setNotice({ kind: "done", text: `Removed ${reply.value.removed.length} unreferenced files.` });
      const again = await send({ command: "check_attachments", args: {} }, "blob_check");
      if (again.ok) {
        setCheck(again.value);
      }
    });

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Attachments
        </h1>
        <span className="status status-pending">
          {links.length} {links.length === 1 ? "file" : "files"}
        </span>
      </header>
      <p className="summary">
        Attach a file from this computer to a posted document or a draft. It is encrypted and kept inside the vault, and
        travels with a backup. Check the files to find any that is missing or changed; none is repaired here.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
      <section className="pane" aria-labelledby="attachments-list-title">
        <div className="pane-body">
          <h2 id="attachments-list-title">Files on this {kind === "document" ? "document" : "draft"}</h2>
          {links.length === 0 ? <p className="pane-empty">No file is attached here.</p> : null}
        </div>
        {links.length === 0 ? null : (
          <table aria-labelledby="attachments-list-title">
            <thead>
              <tr>
                <th scope="col">File</th>
                <th scope="col">Size</th>
                <th scope="col">Attached</th>
                <th scope="col">Save a verified copy to</th>
              </tr>
            </thead>
            <tbody>
              {links.map((link) => (
                <tr key={link.attachment_id}>
                  <th scope="row">{link.file_name}</th>
                  <td>{link.byte_size} bytes</td>
                  <td>{link.linked_at}</td>
                  <td>
                    <input
                      aria-label={`Save ${link.file_name} to`}
                      id={`attachments-save-${link.attachment_id}`}
                      value={saveTo[link.attachment_id] ?? ""}
                      onChange={(event) => setSaveTo({ ...saveTo, [link.attachment_id]: event.target.value })}
                      placeholder="/Users/you/Desktop/copy.pdf"
                      autoComplete="off"
                    />
                    <button type="button" id={`attachments-open-${link.attachment_id}`} onClick={() => open(link)} disabled={busy}>
                      Save copy
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        <div className="pane-foot">
          <h2 id="attachments-check-title">Check every attached file</h2>
          <p>
            Reads each file in the vault, decrypts it and compares its hash with its name. A file is missing, damaged, or
            unreferenced when no document uses it.
          </p>
          <div className="actions">
            <button type="button" id="attachments-check" onClick={verify} disabled={busy}>
              Check files
            </button>
            {isOwner && check !== undefined && check.unreferenced.length > 0 ? (
              <button type="button" id="attachments-clean" onClick={clean} disabled={busy}>
                Remove {check.unreferenced.length} unreferenced {check.unreferenced.length === 1 ? "file" : "files"}
              </button>
            ) : null}
          </div>
          {check !== undefined ? (
            <div aria-live="polite">
              <p>{check.present} verify.</p>
              {check.missing.length > 0 ? (
                <p>
                  Missing: {check.missing.map((problem) => problem.files.join(", ") || problem.blob_key).join("; ")}.
                </p>
              ) : null}
              {check.damaged.length > 0 ? (
                <p>
                  Damaged: {check.damaged.map((problem) => problem.files.join(", ") || problem.blob_key).join("; ")}.
                </p>
              ) : null}
              {check.unreferenced.length > 0 ? (
                <p>
                  {check.unreferenced.length} unreferenced {check.unreferenced.length === 1 ? "file" : "files"}: written, but no document uses{" "}
                  {check.unreferenced.length === 1 ? "it" : "them"}.
                  {isOwner ? "" : " Only an Owner can remove them."}
                </p>
              ) : null}
            </div>
          ) : null}
        </div>
      </section>

      <form className="pane pane-detail" onSubmit={attach} aria-labelledby="attachments-attach-title">
        <div className="pane-body">
        <h2 id="attachments-attach-title">Attach a file</h2>
        <fieldset>
          <legend>Attach to</legend>
          <label className="check">
            <input type="radio" name="attach-kind" checked={kind === "document"} onChange={() => setKind("document")} />
            A posted document
          </label>
          <label className="check">
            <input type="radio" name="attach-kind" checked={kind === "draft"} onChange={() => setKind("draft")} />
            A draft
          </label>
        </fieldset>
        <div className="fields">
          {kind === "document" ? (
            <label>
              Document
              <select id="attachments-document" value={documentId} onChange={(event) => setDocumentId(event.target.value)}>
                <option value="">Choose a document</option>
                {documents.map((document) => (
                  <option key={document.document_id} value={document.document_id}>
                    {`${document.journal_code}-${document.number} · ${document.date} · ${document.narrative}`}
                  </option>
                ))}
              </select>
            </label>
          ) : (
            <label>
              Draft id
              <input id="attachments-draft" value={draftId} onChange={(event) => setDraftId(event.target.value)} autoComplete="off" />
            </label>
          )}
          <label>
            File on this computer
            <input
              id="attachments-path"
              value={filePath}
              onChange={(event) => setFilePath(event.target.value)}
              placeholder="/Users/you/Documents/invoice-77.pdf"
              autoComplete="off"
            />
          </label>
        </div>
        </div>
        <div className="pane-foot">
          <div className="actions">
            <button type="submit" className="primary" disabled={busy}>
              Attach file <kbd>Enter</kbd>
            </button>
          </div>
        </div>
      </form>
      </div>
    </main>
  );
}
