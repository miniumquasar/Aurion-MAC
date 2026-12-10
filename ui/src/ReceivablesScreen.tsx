import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ContactRecord } from "./generated/ContactRecord";
import type { OpenItemRecord } from "./generated/OpenItemRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const KIND_LABEL: Record<OpenItemRecord["document_type"], string> = {
  sales_invoice: "Invoice",
  purchase_bill: "Bill",
  customer_receipt: "Receipt",
  supplier_payment: "Payment",
  bank_spend: "Bank spend",
  bank_receive: "Bank receipt",
  bank_transfer: "Bank transfer",
  sales_credit_note: "Credit note",
  purchase_credit_note: "Supplier credit note",
};

// The Receivables screen: every open receivable and every receipt that is not
// fully allocated, as the kernel derives them. A receipt shows as a negative
// amount. An invoice can be reversed from its row, which the kernel refuses
// while it has a live allocation; an allocation is cancelled by its number.
export function ReceivablesScreen({ active, titleId }: ScreenProps) {
  const [items, setItems] = useState<OpenItemRecord[]>([]);
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [allocationId, setAllocationId] = useState("");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const contactReply = await send({ command: "list_contacts", args: {} }, "contact_list");
    if (contactReply.ok) {
      setContacts(contactReply.value);
    }
    const reply = await send({ command: "list_open_items", args: { side: "receivable" } }, "open_item_list");
    if (reply.ok) {
      setItems(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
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
    try {
      await work();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const reverse = (item: OpenItemRecord) =>
    guarded(async () => {
      const reply = await send(
        { command: "reverse_document", args: { document_id: item.document_id, idempotency_key: crypto.randomUUID() } },
        "commit_receipt",
      );
      if (reply.ok) {
        setNotice({ kind: "done", text: `Reversed ${item.journal_code}-${item.number} with ${reply.value.journal_code}-${reply.value.number}.` });
        await reload();
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    });

  const unallocate = (event: FormEvent) => {
    event.preventDefault();
    void guarded(async () => {
      const reply = await send(
        { command: "unallocate", args: { allocation_id: allocationId.trim(), idempotency_key: crypto.randomUUID() } },
        "allocation_receipt",
      );
      if (reply.ok) {
        setNotice({ kind: "done", text: `Allocation ${allocationId.trim()} is cancelled by allocation ${reply.value.allocation_id}.` });
        setAllocationId("");
        await reload();
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    });
  };

  const nameOf = (id: string) => contacts.find((contact) => contact.contact_id === id)?.name ?? id;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Receivables
        </h1>
        <span className="status status-pending">{items.length} open</span>
      </header>
      <p className="summary">
        Open invoices, and receipts that are not fully allocated (shown negative). Allocate a receipt on the
        Receipt and payment screen. An allocation is cancelled by its number.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
      <section className="pane" aria-labelledby="receivables-title">
      <div className="pane-body">
        <h2 id="receivables-title">Open receivables</h2>
      </div>
      {items.length === 0 ? (
        <p className="pane-empty">Nothing is open.</p>
      ) : (
        <table aria-labelledby="receivables-title">
          <thead>
            <tr>
              <th scope="col">Document</th>
              <th scope="col">Kind</th>
              <th scope="col">Customer</th>
              <th scope="col">Date</th>
              <th scope="col">Due</th>
              <th scope="col" className="amount">
                Original
              </th>
              <th scope="col" className="amount">
                Open
              </th>
              <th scope="col">
                <span className="visually-hidden">Reverse</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {items.map((item) => (
              <tr key={item.document_id}>
                <th scope="row">
                  {item.journal_code}-{item.number}
                </th>
                <td>{KIND_LABEL[item.document_type]}</td>
                <td>{nameOf(item.contact_id)}</td>
                <td>{item.date}</td>
                <td>{item.due_date ?? ""}</td>
                <td className="amount">{item.original}</td>
                <td className="amount">{item.open}</td>
                <td>
                  <button type="button" disabled={busy} onClick={() => void reverse(item)} aria-label={`Reverse ${item.journal_code}-${item.number}`}>
                    Reverse
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
      </section>

      <aside className="pane pane-detail" aria-label="Allocation actions">
        <form className="pane-body" onSubmit={unallocate} aria-labelledby="unallocate-title">
          <h2 id="unallocate-title">Un-allocate</h2>
          <div className="fields">
            <label>
              Allocation number
              <input value={allocationId} onChange={(event) => setAllocationId(event.target.value)} autoComplete="off" required />
            </label>
          </div>
          <div className="actions">
            <button type="submit" disabled={busy}>
              Un-allocate
            </button>
          </div>
        </form>
      </aside>
      </div>
    </main>
  );
}
