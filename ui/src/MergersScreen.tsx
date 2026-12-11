import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { FigureTable } from "./CapitalReturnsScreen";
import { send } from "./channel";
import type { DealRecord } from "./generated/DealRecord";
import type { DealTerms } from "./generated/DealTerms";
import type { MergersView } from "./generated/MergersView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// A deal as the person types it: every amount, count and rate is text the kernel reads.
type Form = {
  dealId: string | null;
  version: number | undefined;
  name: string;
  terms: DealTerms;
};

function freshForm(): Form {
  return {
    dealId: null,
    version: undefined,
    name: "",
    terms: {
      acquirer_net_income: "",
      acquirer_shares: "",
      share_price: "",
      target_net_income: "",
      purchase_price: "",
      cash_percent: "",
      debt_percent: "",
      shares_percent: "",
      debt_rate: "",
      cash_rate: "",
      tax_rate: "",
      synergies: "",
      transaction_costs: "",
    },
  };
}

function formOf(record: DealRecord): Form {
  return { dealId: record.deal_id, version: record.version, name: record.name, terms: record.terms };
}

function statusOf(verdict: string): string {
  if (verdict === "Accretive") {
    return "status status-pass";
  }
  return verdict === "Dilutive" ? "status status-fail" : "status status-pending";
}

// The Mergers and acquisitions screen: a deal names the acquirer, the target,
// the financing mix and the rates. A save adds a version. Earnings per share
// with and without the deal are the kernel's reading of the saved version,
// each figure with its assumption. Nothing here posts or drafts, and every
// figure is the kernel's text; the screen computes none.
export function MergersScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [view, setView] = useState<MergersView | undefined>(undefined);
  const [form, setForm] = useState<Form>(freshForm);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const reload = useCallback(async () => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "mergers", args: {} }, "mergers");
    if (turn !== asked.current) {
      return;
    }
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

  const edit = (key: keyof DealTerms, text: string) => setForm((current) => ({ ...current, terms: { ...current.terms, [key]: text } }));

  const incomplete = form.name.trim() === "" || Object.values(form.terms).some((text) => text.trim() === "");

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (incomplete || inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send({ command: "save_deal", args: { deal_id: form.dealId, name: form.name, terms: form.terms } }, "deal_saved");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.dealId !== null && reply.value.version === form.version;
      setForm(formOf(reply.value));
      setNotice({
        kind: "done",
        text: unchanged
          ? `Nothing changed; ${reply.value.name} stays at version ${reply.value.version}.`
          : `Saved version ${reply.value.version}. Nothing is posted.`,
      });
      await reload();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const startNew = () => {
    setForm(freshForm());
    document.getElementById("deal-name")?.focus();
  };

  const choose = (deal: DealRecord) => {
    setForm(formOf(deal));
    setNotice({ kind: "done", text: `Loaded ${deal.name} into the form.` });
  };

  const deals = view?.deals ?? [];
  const chosen = deals.find((item) => item.deal.deal_id === form.dealId);
  const netIncome = view?.net_income ?? null;
  const breakEven = chosen?.lines.find((line) => line.label === "Break-even synergies")?.value ?? "n/a";

  const term = (key: keyof DealTerms, label: string, inputMode: "decimal" | "numeric" = "decimal", describedBy?: string) => (
    <label>
      {label}
      <input
        className="amount"
        value={form.terms[key]}
        onChange={(event) => edit(key, event.target.value)}
        autoComplete="off"
        inputMode={inputMode}
        aria-describedby={describedBy}
        required
      />
    </label>
  );

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Mergers and acquisitions
        </h1>
      </header>
      <p className="summary">Earnings per share with and without the deal, each figure with its assumption. Nothing is posted.</p>
      <Notices notice={notice} />

      {chosen === undefined ? null : (
        <dl className="stats" aria-label={`The earnings effect of ${chosen.deal.name}, version ${chosen.deal.version}, in ${view?.currency ?? ""}`}>
          <div className="stat">
            <dt>Standalone EPS</dt>
            <dd>{chosen.standalone_eps}</dd>
          </div>
          <div className="stat">
            <dt>Pro forma EPS</dt>
            <dd>{chosen.pro_forma_eps}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Accretion or dilution</dt>
            <dd>
              {chosen.change} ({chosen.percent})
            </dd>
          </div>
          <div className="stat">
            <dt>Break-even synergies</dt>
            <dd>{breakEven}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="deals-title">
          <div className="pane-body">
            <h2 id="deals-title">
              Deals <span className="count">{deals.length}</span>
            </h2>
            {view !== undefined && deals.length === 0 ? <p className="pane-empty">No deals yet. Write the first one in the form.</p> : null}
            <div className="actions">
              <button type="button" onClick={startNew}>
                New deal
              </button>
            </div>
          </div>
          {deals.length === 0 ? null : (
            <table aria-labelledby="deals-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Verdict</th>
                  <th scope="col">Version</th>
                </tr>
              </thead>
              <tbody>
                {deals.map(({ deal, verdict }) => (
                  <tr
                    key={deal.deal_id}
                    tabIndex={0}
                    className={deal.deal_id === form.dealId ? "row-action row-current" : "row-action"}
                    aria-label={`Deal ${deal.name}, ${verdict}, version ${deal.version}. Press Enter to load it into the form and show its earnings effect.`}
                    onClick={() => choose(deal)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        choose(deal);
                      }
                    }}
                  >
                    <th scope="row">{deal.name}</th>
                    <td>
                      <span className={statusOf(verdict)}>{verdict}</span>
                    </td>
                    <td>
                      <span className="count">{deal.version}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The deal in the form">
          <form className="pane-body" onSubmit={(event) => void save(event)} aria-labelledby="deal-form-title">
            <h2 id="deal-form-title">{form.dealId === null ? "New deal" : form.name}</h2>
            <div className="fields">
              <label className="wide">
                Name
                <input id="deal-name" value={form.name} onChange={(event) => setForm((current) => ({ ...current, name: event.target.value }))} autoComplete="off" required />
              </label>
            </div>

            <fieldset>
              <legend>Acquirer</legend>
              <div className="fields">
                {term("acquirer_net_income", "Net income", "decimal", netIncome === null ? undefined : "deal-books-hint")}
                {netIncome === null ? null : (
                  <p id="deal-books-hint" className="hint">
                    From the books: {netIncome.value}. {netIncome.basis}
                  </p>
                )}
                {term("acquirer_shares", "Shares in issue", "numeric")}
                {term("share_price", "Share price")}
              </div>
            </fieldset>

            <fieldset>
              <legend>Target</legend>
              <div className="fields">
                {term("target_net_income", "Net income")}
                {term("purchase_price", "Purchase price")}
                {term("transaction_costs", "Transaction costs")}
              </div>
            </fieldset>

            <fieldset>
              <legend>Financing mix %</legend>
              <div className="fields">
                {term("cash_percent", "Cash")}
                {term("debt_percent", "New debt")}
                {term("shares_percent", "New shares")}
              </div>
            </fieldset>

            <fieldset>
              <legend>Rates and synergies</legend>
              <div className="fields">
                {term("debt_rate", "Debt rate %")}
                {term("cash_rate", "Cash rate %")}
                {term("tax_rate", "Tax rate %")}
                {term("synergies", "Yearly pre-tax synergies")}
              </div>
            </fieldset>

            <div className="actions">
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
          </form>
          {chosen === undefined ? null : (
            <div className="pane-body">
              <h2 id="deal-effect-title">
                Earnings effect, version {chosen.deal.version}
              </h2>
              {chosen.lines.length === 0 ? (
                <p className="hint">{chosen.verdict}</p>
              ) : (
                <FigureTable labelledBy="deal-effect-title" rows={chosen.lines.map((line) => [line.label, line])} />
              )}
            </div>
          )}
        </aside>
      </div>
    </main>
  );
}
