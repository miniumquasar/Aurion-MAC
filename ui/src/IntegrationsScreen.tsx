import type { Screen, ScreenProps } from "./App";

type IntegrationsProps = ScreenProps & { onNavigate: (screen: Screen) => void };

// Every way data enters or leaves this book. AURION has no network code, so
// each one is a file a person chooses and carries; this page only points at
// the screen that reads or writes it.
const EXCHANGES: { id: string; name: string; way: string; file: string; screen: Screen; open: string }[] = [
  { id: "bank", name: "Bank statements", way: "In", file: "A bank CSV file under the columns you name; a line already stored is skipped.", screen: "bank_import", open: "Import statement" },
  { id: "opening", name: "Opening balances", way: "In", file: "A trial balance file, posted once and only when its debits equal its credits.", screen: "opening_balances", open: "Opening balances" },
  { id: "attachments", name: "Attachments", way: "In", file: "Any file kept with a document or a draft, stored encrypted in the vault.", screen: "attachments", open: "Attachments" },
  { id: "packs", name: "Rule packs", way: "In", file: "A tax rule pack installed into the library on this computer.", screen: "packs", open: "Packs" },
  { id: "sealed", name: "Sealed sales documents", way: "Out and in", file: "A posted sales document sealed for the buyer; a seller's sealed file becomes a supplier bill draft.", screen: "sealed_ledger", open: "Sealed ledger" },
  { id: "returns", name: "Entity returns", way: "Out and in", file: "Each book exports its balances as a sealed return; the parent book imports them.", screen: "consolidation", open: "Consolidation" },
  { id: "trail", name: "Audit trail", way: "Out", file: "Every audit row, with a detached SHA-256 file beside it.", screen: "close", open: "Close" },
  { id: "backup", name: "Backup and restore", way: "Out and in", file: "The whole vault, still encrypted, to a folder you choose.", screen: "vault", open: "Vault" },
];

export function IntegrationsScreen({ active, titleId, onNavigate }: IntegrationsProps) {
  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Integrations
        </h1>
        <span className="status status-pending">{EXCHANGES.length} file exchanges</span>
      </header>
      <p className="summary">
        The air-gap is on: AURION has no network code. Data enters or leaves this book only as a file you choose, on the
        screen that reads or writes it.
      </p>
      <section className="pane" aria-labelledby="integrations-list-title">
        <div className="pane-body">
          <h2 id="integrations-list-title">File exchanges</h2>
        </div>
        <table>
          <thead>
            <tr>
              <th scope="col">Exchange</th>
              <th scope="col">Direction</th>
              <th scope="col">File</th>
              <th scope="col">Go to</th>
            </tr>
          </thead>
          <tbody>
            {EXCHANGES.map((exchange) => (
              <tr key={exchange.id}>
                <th scope="row">{exchange.name}</th>
                <td>{exchange.way}</td>
                <td>{exchange.file}</td>
                <td>
                  <button type="button" id={`integrations-open-${exchange.id}`} onClick={() => onNavigate(exchange.screen)}>
                    {exchange.open}
                  </button>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </main>
  );
}
