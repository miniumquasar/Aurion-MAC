import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { SecondBookRecord } from "./generated/SecondBookRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

type Props = { active: boolean; accounts: AccountRecord[] };

// Second books (the multi-book gate): a multi-country vault may keep a second book beside its
// statutory one. Every posting is recognised in it under its own policy: here, accounts the
// statutory book uses that this book replaces. The switch is off until the Owner turns it on,
// and the policy is provisional until the accounting lead cites one.
export function SecondBooksPanel({ active, accounts }: Props) {
  const [enabled, setEnabled] = useState(false);
  const [books, setBooks] = useState<SecondBookRecord[]>([]);
  const [name, setName] = useState("");
  const [from, setFrom] = useState("");
  const [to, setTo] = useState("");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const features = await send({ command: "later_features", args: {} }, "later_features");
    if (features.ok) {
      setEnabled(features.value.multi_book);
    }
    const list = await send({ command: "second_books", args: {} }, "second_book_list");
    if (list.ok) {
      setBooks(list.value);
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
    await work();
    inFlight.current = false;
    setBusy(false);
  };

  const toggle = () =>
    guarded(async () => {
      const reply = await send(
        { command: "save_vault_setting", args: { change: { kind: "later_feature", feature: "multi_book", enabled: !enabled, port: null } } },
        "master_data_receipt",
      );
      if (reply.ok) {
        setNotice({ kind: "done", text: `Second books are now ${enabled ? "off" : "on"}.` });
        await reload();
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    });

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void guarded(async () => {
      const remap = from !== "" && to !== "" ? [{ from, to }] : [];
      const reply = await send({ command: "enable_second_book", args: { name, remap } }, "master_data_receipt");
      if (reply.ok) {
        setNotice({ kind: "done", text: `Added the second book ${name}.` });
        setName("");
        await reload();
      } else {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      }
    });
  };

  const label = (id: string) => {
    const account = accounts.find((candidate) => candidate.account_id === id);
    return account === undefined ? id : `${account.code} ${account.name}`;
  };

  const choose = (id: string, value: string, onChange: (next: string) => void) => (
    <select id={id} value={value} onChange={(event) => onChange(event.target.value)}>
      <option value="">Choose an account</option>
      {accounts.map((account) => (
        <option key={account.account_id} value={account.account_id}>
          {account.code} {account.name}
        </option>
      ))}
    </select>
  );

  return (
    <section className="pane" aria-labelledby="second-books-title">
      <div className="pane-body">
        <h2 id="second-books-title">
          Second books <span className="count">{books.length}</span>
        </h2>
        <p className="summary">
          Second books are {enabled ? "on" : "off"} for this vault. Only a multi-country vault can keep one, and its
          policy is provisional until the accounting lead confirms it.{" "}
          <button type="button" id="second-books-toggle" disabled={busy} onClick={() => void toggle()}>
            {enabled ? "Turn second books off" : "Turn second books on"}
          </button>
        </p>
        <Notices notice={notice} />
        {books.map((book) => (
          <table key={book.second_book_id} aria-label={`Balances of ${book.name}`}>
            <caption>{book.name}</caption>
            <thead>
              <tr>
                <th scope="col">Account</th>
                <th scope="col" className="amount">
                  Debit
                </th>
                <th scope="col" className="amount">
                  Credit
                </th>
              </tr>
            </thead>
            <tbody>
              {book.balances.map((balance) => (
                <tr key={balance.account_id}>
                  <th scope="row">{label(balance.account_id)}</th>
                  <td className="amount">{balance.debit}</td>
                  <td className="amount">{balance.credit}</td>
                </tr>
              ))}
            </tbody>
          </table>
        ))}
        {enabled ? (
          <form onSubmit={onSubmit} aria-labelledby="second-book-form-title">
            <h3 id="second-book-form-title">Add a second book</h3>
            <div className="fields">
              <label>
                Name
                <input
                  id="second-book-name"
                  value={name}
                  onChange={(event) => setName(event.target.value)}
                  autoComplete="off"
                  required
                />
              </label>
              <label>
                Statutory account
                {choose("second-book-from", from, setFrom)}
              </label>
              <label>
                Recognised in this book on
                {choose("second-book-to", to, setTo)}
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary" disabled={busy}>
                Add second book
              </button>
            </div>
          </form>
        ) : null}
      </div>
    </section>
  );
}
