import { useCallback, useEffect, useRef, useState } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ContactRecord } from "./generated/ContactRecord";
import type { OpenItemRecord } from "./generated/OpenItemRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The Payables screen: what is owed to each supplier, one row per open bill,
// as the kernel derives it from the posted bills. The total is the kernel's own
// figure for the AP control account, so the screen adds nothing up. A bill
// can be reversed from its row; the payable then closes.
export function PayablesScreen({ active, titleId }: ScreenProps) {
  const [items, setItems] = useState<OpenItemRecord[]>([]);
  const [suppliers, setSuppliers] = useState<ContactRecord[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const contacts = await send({ command: "list_contacts", args: {} }, "contact_list");
    if (contacts.ok) {
      setSuppliers(contacts.value);
    }
    const reply = await send({ command: "list_open_items", args: { side: "payable" } }, "open_item_list");
    if (reply.ok) {
      setItems(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const reverse = async (item: OpenItemRecord) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    const reply = await send(
      {
        command: "reverse_document",
        args: { document_id: item.document_id, idempotency_key: crypto.randomUUID() },
      },
      "commit_receipt",
    );
    if (reply.ok) {
      setNotice({
        kind: "done",
        text: `Reversed ${item.journal_code}-${item.number} with ${reply.value.journal_code}-${reply.value.number}.`,
      });
      await reload();
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
    inFlight.current = false;
    setBusy(false);
  };

  const nameOf = (id: string) => suppliers.find((contact) => contact.contact_id === id)?.name ?? id;

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Payables
        </h1>
        <span className="status status-pending">{items.length} open</span>
      </header>
      <p className="summary">
        Each row is a posted bill that is still owed. Enter on a Reverse button reverses that bill. Post a new
        bill on the Supplier bill screen.
      </p>
      <Notices notice={notice} />
      <section className="pane" aria-labelledby="payables-title">
      <div className="pane-body">
        <h2 id="payables-title">Open payables</h2>
      </div>
      {items.length === 0 ? (
        <p className="pane-empty">Nothing is owed to suppliers.</p>
      ) : (
        <table aria-labelledby="payables-title">
          <thead>
            <tr>
              <th scope="col">Bill</th>
              <th scope="col">Supplier</th>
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
    </main>
  );
}
