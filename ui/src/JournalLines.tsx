import type { AccountRecord } from "./generated/AccountRecord";

// A line of the grid. `key` only identifies the row for React and for
// focus; it never leaves the screen.
export type Line = { key: string; account_id: string; debit: string; credit: string; narrative: string };

export function blankLine(): Line {
  return { key: crypto.randomUUID(), account_id: "", debit: "", credit: "", narrative: "" };
}

export function isBlank(line: Line): boolean {
  return line.account_id === "" && line.debit === "" && line.credit === "" && line.narrative === "";
}

type JournalLinesProps = {
  lines: Line[];
  activeAccounts: AccountRecord[];
  accountLabel: (accountId: string) => string;
  editLine: (key: string, changes: Partial<Line>) => void;
  addLine: () => void;
  removeLine: (index: number) => void;
};

// The grid of journal lines and its "Add line" foot, shared by the Journal
// entry and Recurring journals screens. Amounts stay the text a person typed.
export function JournalLines({ lines, activeAccounts, accountLabel, editLine, addLine, removeLine }: JournalLinesProps) {
  const lastKey = lines.at(-1)?.key;
  return (
    <>
    <table className="grid" aria-label="Journal lines">
      <thead>
        <tr>
          <th scope="col">Account</th>
          <th scope="col" className="amount">
            Debit
          </th>
          <th scope="col" className="amount">
            Credit
          </th>
          <th scope="col">Line narrative</th>
          <th scope="col">
            <span className="visually-hidden">Actions</span>
          </th>
        </tr>
      </thead>
      <tbody>
        {lines.map((line, index) => {
          const position = `line ${index + 1}`;
          const inactive = line.account_id !== "" && !activeAccounts.some((account) => account.account_id === line.account_id);
          return (
            <tr
              key={line.key}
              onKeyDown={(event) => {
                if ((event.ctrlKey || event.metaKey) && event.key === "Backspace") {
                  event.preventDefault();
                  if (!event.repeat) {
                    removeLine(index);
                  }
                }
              }}
            >
              <td>
                <select
                  id={`line-account-${line.key}`}
                  aria-label={`Account, ${position}`}
                  value={line.account_id}
                  onChange={(event) => editLine(line.key, { account_id: event.target.value })}
                >
                  <option value="">Choose an account</option>
                  {activeAccounts.map((account) => (
                    <option key={account.account_id} value={account.account_id}>
                      {account.code} {account.name}
                    </option>
                  ))}
                  {inactive && <option value={line.account_id}>{accountLabel(line.account_id)} (inactive)</option>}
                </select>
              </td>
              <td>
                <input
                  className="amount"
                  aria-label={`Debit, ${position}`}
                  value={line.debit}
                  onChange={(event) => editLine(line.key, { debit: event.target.value })}
                  inputMode="decimal"
                  autoComplete="off"
                />
              </td>
              <td>
                <input
                  className="amount"
                  aria-label={`Credit, ${position}`}
                  value={line.credit}
                  onChange={(event) => editLine(line.key, { credit: event.target.value })}
                  inputMode="decimal"
                  autoComplete="off"
                />
              </td>
              <td>
                <input
                  aria-label={`Line narrative, ${position}`}
                  value={line.narrative}
                  onChange={(event) => editLine(line.key, { narrative: event.target.value })}
                  autoComplete="off"
                  onKeyDown={(event) => {
                    const plain = !event.ctrlKey && !event.metaKey && !event.altKey && !event.shiftKey;
                    if (event.key === "Enter" && plain && line.key === lastKey) {
                      event.preventDefault();
                      addLine();
                    }
                  }}
                />
              </td>
              <td>
                <button type="button" onClick={() => removeLine(index)} aria-label={`Remove ${position}`}>
                  Remove
                </button>
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>

    <div className="pane-foot">
      <button type="button" onClick={addLine}>
        Add line
      </button>
    </div>
    </>
  );
}
