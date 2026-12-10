import { useCallback, useEffect, useState } from "react";
import type { FormEvent } from "react";

import type { DrillProps, ScreenProps } from "./App";
import { send, today } from "./channel";
import type { AgedListRecord } from "./generated/AgedListRecord";
import type { ContactRecord } from "./generated/ContactRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Side = "receivable" | "payable";

// An aged list: what is open on the side as at a date, in the buckets of the
// vault setting `aged_buckets`. Every figure is text written by the kernel,
// including the totals and the control account's balance, so the two can be
// compared by eye; a receipt or payment that is not fully allocated shows as a
// negative item. Enter on an item opens its postings.
export function AgedListScreen({
  active,
  titleId,
  side,
  screen,
  onDrill,
}: ScreenProps & DrillProps & { side: Side; screen: "aged_receivables" | "aged_payables" }) {
  const [asOf, setAsOf] = useState(today);
  const [contacts, setContacts] = useState<ContactRecord[]>([]);
  const [list, setList] = useState<AgedListRecord | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const label = side === "receivable" ? "Aged receivables" : "Aged payables";

  const run = useCallback(async () => {
    const reply = await send({ command: "aged_list", args: { side, as_of: asOf } }, "aged_list");
    if (reply.ok) {
      setList(reply.value);
      setNotice({
        kind: "done",
        text: `${label} as at ${reply.value.as_of}: total ${reply.value.total}, control account ${reply.value.control_total}.`,
      });
    } else {
      setList(undefined);
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
  }, [side, asOf, label]);

  useEffect(() => {
    if (active) {
      void (async () => {
        const reply = await send({ command: "list_contacts", args: {} }, "contact_list");
        if (reply.ok) {
          setContacts(reply.value);
        }
        await run();
      })();
    }
    // The list is read when the screen is opened; Run reads it again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active]);

  const nameOf = (id: string) => contacts.find((contact) => contact.contact_id === id)?.name ?? id;

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void run();
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          {label}
        </h1>
        <form className="fields" onSubmit={onSubmit} aria-label={`${label} date`}>
          <label>
            As at
            <input value={asOf} onChange={(event) => setAsOf(event.target.value)} placeholder="YYYY-MM-DD" autoComplete="off" required />
          </label>
          <button type="submit" className="primary">
            Run <kbd>Enter</kbd>
          </button>
        </form>
        <span className={list === undefined ? "status status-pending" : "status status-pass"}>
          {list === undefined ? "Not run" : `As at ${list.as_of}`}
        </span>
      </header>
      <p className="summary">
        What is open as at a date, aged by the days past its due date (from its date when it has none), in the
        buckets of the vault setting. The total equals the control account.
      </p>
      <Notices notice={notice} />

      <dl className="stats" aria-label={`${label} totals`}>
        <div className="stat stat-key">
          <dt>Total open</dt>
          <dd>{list?.total ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Control account</dt>
          <dd>{list?.control_total ?? "–"}</dd>
        </div>
        <div className="stat">
          <dt>Open</dt>
          <dd className="stat-words">
            {list === undefined ? "–" : `${list.items.length} items, ${list.rows.length} ${side === "receivable" ? "customers" : "suppliers"}`}
          </dd>
        </div>
      </dl>

      {list !== undefined && (
        <section className="pane" aria-label={label}>
          <div className="pane-body">
            <h2 id={`${screen}-rows`}>By {side === "receivable" ? "customer" : "supplier"}</h2>
          </div>
          {list.rows.length === 0 ? (
            <p className="pane-empty">Nothing is open.</p>
          ) : (
            <table aria-labelledby={`${screen}-rows`}>
              <thead>
                <tr>
                  <th scope="col">{side === "receivable" ? "Customer" : "Supplier"}</th>
                  {list.bucket_labels.map((name) => (
                    <th scope="col" className="amount" key={name}>
                      {name}
                    </th>
                  ))}
                  <th scope="col" className="amount">
                    Total
                  </th>
                </tr>
              </thead>
              <tbody>
                {list.rows.map((row) => (
                  <tr key={row.contact_id}>
                    <th scope="row">{nameOf(row.contact_id)}</th>
                    {row.buckets.map((amount, index) => (
                      <td className="amount" key={list.bucket_labels[index]}>
                        {amount}
                      </td>
                    ))}
                    <td className="amount">{row.total}</td>
                  </tr>
                ))}
              </tbody>
              <tfoot>
                <tr>
                  <th scope="row">Total</th>
                  {list.bucket_totals.map((amount, index) => (
                    <td className="amount" key={list.bucket_labels[index]}>
                      {amount}
                    </td>
                  ))}
                  <td className="amount">{list.total}</td>
                </tr>
                <tr>
                  <th scope="row">Control account</th>
                  <td className="amount" colSpan={list.bucket_labels.length + 1}>
                    {list.control_total}
                  </td>
                </tr>
              </tfoot>
            </table>
          )}

          <div className="pane-body">
            <h2 id={`${screen}-items`}>Items</h2>
          </div>
          <table aria-labelledby={`${screen}-items`}>
            <thead>
              <tr>
                <th scope="col">Document</th>
                <th scope="col">{side === "receivable" ? "Customer" : "Supplier"}</th>
                <th scope="col">Date</th>
                <th scope="col">Due</th>
                <th scope="col">Bucket</th>
                <th scope="col" className="amount">
                  Open
                </th>
              </tr>
            </thead>
            <tbody>
              {list.items.map((item) => {
                const rowId = `${screen}-item-${item.document_id}`;
                const open = () =>
                  onDrill({
                    target: { target: "document", value: { document_id: item.document_id } },
                    title: `Postings of ${item.journal_code}-${item.number}`,
                    back: screen,
                    backFocusId: rowId,
                  });
                return (
                  <tr
                    key={item.document_id}
                    id={rowId}
                    tabIndex={0}
                    className="row-action"
                    onClick={open}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        open();
                      }
                    }}
                  >
                    <th scope="row">
                      {item.journal_code}-{item.number}
                    </th>
                    <td>{nameOf(item.contact_id)}</td>
                    <td>{item.date}</td>
                    <td>{item.due_date ?? ""}</td>
                    <td>{list.bucket_labels[item.bucket]}</td>
                    <td className="amount">{item.open}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </section>
      )}
    </main>
  );
}
