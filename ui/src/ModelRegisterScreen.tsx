import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent, KeyboardEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ModelEntry } from "./generated/ModelEntry";
import type { ModelKind } from "./generated/ModelKind";
import type { ModelRegisterView } from "./generated/ModelRegisterView";
import type { ModelStanding } from "./generated/ModelStanding";
import type { ReviewOutcome } from "./generated/ReviewOutcome";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const KIND_LABEL: Record<ModelKind, string> = {
  forecast: "Forecast",
  driver: "Driver",
  scenario: "Scenario",
  budget: "Budget",
  capital_project: "Capital project",
  credit_loss_matrix: "Credit-loss matrix",
  capital_structure: "Capital structure",
  valuation: "Valuation",
  tax_computation: "Tax computation",
  treatment_skill: "Treatment skill",
  recurring_journal: "Recurring journal",
};

const KINDS = Object.keys(KIND_LABEL) as ModelKind[];

const OUTCOME_LABEL: Record<ReviewOutcome, string> = { approved: "Approved", changes_needed: "Changes needed" };

const OUTCOME_CLASS: Record<ReviewOutcome, string> = {
  approved: "status status-pass",
  changes_needed: "status status-fail",
};

const STANDING_CLASS: Record<ModelStanding, string> = {
  approved: "status status-pass",
  changes_needed: "status status-fail",
  not_reviewed_since: "status status-pending",
  not_reviewed: "status status-pending",
};

const keyOf = (entry: ModelEntry) => `${entry.kind}:${entry.object_id}`;

// The review of one model as the person writes it; "" is no outcome chosen yet.
type Form = { key: string; outcome: ReviewOutcome | ""; note: string };

const onEnter = (act: () => void) => (event: KeyboardEvent) => {
  if (event.key === "Enter") {
    event.preventDefault();
    act();
  }
};

// The Model register screen: every saved model, its owner, its current
// version and where its review stands, with each review a person recorded.
// A review is a note on one version; nothing here posts, approves a draft or
// changes a model. Every count is the kernel's, but for the length of a list.
export function ModelRegisterScreen({ active, titleId }: ScreenProps) {
  const [view, setView] = useState<ModelRegisterView | undefined>(undefined);
  // The kind listed; null lists every kind.
  const [kind, setKind] = useState<ModelKind | null>(null);
  const [form, setForm] = useState<Form | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  // Counts the register requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);
  // The id of the element that takes focus after the next render.
  const focusTarget = useRef<string | undefined>(undefined);

  const load = useCallback(async (asking: ModelKind | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "model_register", args: { kind: asking } }, "model_register");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setView(reply.value);
  }, []);

  // Activation and a change of kind both read the register again.
  useEffect(() => {
    if (active) {
      void load(kind);
    }
  }, [active, kind, load]);

  useEffect(() => {
    if (focusTarget.current !== undefined) {
      document.getElementById(focusTarget.current)?.focus();
      focusTarget.current = undefined;
    }
  });

  const entries = view?.entries ?? [];
  // A model that is no longer listed is not shown and cannot be reviewed.
  const chosen = form === undefined ? undefined : entries.find((entry) => keyOf(entry) === form.key);
  const incomplete = form === undefined || form.outcome === "" || form.note.trim() === "";

  const choose = (entry: ModelEntry) => {
    const key = keyOf(entry);
    focusTarget.current = "model-outcome";
    // Choosing the same model again keeps what was typed; a new object still renders, so focus moves now.
    setForm((current) => (current?.key === key ? { ...current } : { key, outcome: "", note: "" }));
  };

  const edit = (changes: Partial<Form>) => setForm((current) => (current === undefined ? current : { ...current, ...changes }));

  const review = (event: FormEvent) => {
    event.preventDefault();
    if (form === undefined || chosen === undefined || form.outcome === "" || form.note.trim() === "" || inFlight.current) {
      return;
    }
    const outcome = form.outcome;
    inFlight.current = true;
    setBusy(true);
    void (async () => {
      try {
        const reply = await send(
          {
            command: "review_model",
            args: { kind: chosen.kind, object_id: chosen.object_id, version: chosen.version, outcome, note: form.note },
          },
          "model_reviewed",
        );
        if (!reply.ok) {
          // A refusal such as SetChanged means the list is stale: read it again so a retry reads the new version.
          setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
          await load(kind);
          return;
        }
        setNotice({
          kind: "done",
          text: `Recorded review ${reply.value.review_no} of ${chosen.name}, version ${reply.value.model_version}. Nothing is posted.`,
        });
        // Another model chosen while the request was in flight keeps its text.
        setForm((current) => (current?.key === form.key ? { ...current, outcome: "", note: "" } : current));
        await load(kind);
      } finally {
        inFlight.current = false;
        setBusy(false);
      }
    })();
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Model register
        </h1>
        <label className="page-head-field">
          Kind
          <select value={kind ?? ""} disabled={busy} onChange={(event) => setKind(event.target.value === "" ? null : (event.target.value as ModelKind))}>
            <option value="">Every kind</option>
            {KINDS.map((option) => (
              <option key={option} value={option}>
                {KIND_LABEL[option]}
              </option>
            ))}
          </select>
        </label>
      </header>
      <p className="summary">Nothing is posted.</p>
      <Notices notice={notice} />

      {view === undefined ? null : (
        <dl className="stats" aria-label={view.kind === null ? "Every saved model" : `Saved models of kind ${KIND_LABEL[view.kind]}`}>
          <div className="stat">
            <dt>Models</dt>
            <dd>{view.models}</dd>
          </div>
          <div className="stat">
            <dt>Reviewed at current version</dt>
            <dd>{view.reviewed}</dd>
          </div>
          <div className="stat stat-key">
            <dt>Not reviewed</dt>
            <dd>{view.not_reviewed}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="models-title">
          <div className="pane-body">
            <h2 id="models-title">
              Models <span className="count">{entries.length}</span>
            </h2>
            {view !== undefined && entries.length === 0 ? (
              <p className="pane-empty">{view.kind === null ? "No model has been saved yet." : "No model of this kind has been saved."}</p>
            ) : null}
          </div>
          {entries.length === 0 ? null : (
            <table aria-labelledby="models-title">
              <thead>
                <tr>
                  <th scope="col">Kind</th>
                  <th scope="col">Name</th>
                  <th scope="col" className="amount">
                    Version
                  </th>
                  <th scope="col">Owner</th>
                  <th scope="col">Saved by</th>
                  <th scope="col">Saved at</th>
                  <th scope="col">Status</th>
                </tr>
              </thead>
              <tbody>
                {entries.map((entry) => (
                  <tr
                    key={keyOf(entry)}
                    tabIndex={0}
                    className={entry === chosen ? "row-action row-current" : "row-action"}
                    aria-label={`${KIND_LABEL[entry.kind]} ${entry.name}, version ${entry.version}. ${entry.standing_text}. Press Enter to review it.`}
                    onClick={() => choose(entry)}
                    onKeyDown={onEnter(() => choose(entry))}
                  >
                    <td>{KIND_LABEL[entry.kind]}</td>
                    <th scope="row">{entry.name}</th>
                    <td className="amount">{entry.version}</td>
                    <td>{entry.owner}</td>
                    <td>{entry.saved_by}</td>
                    <td>{entry.saved_at}</td>
                    <td>
                      <span className={STANDING_CLASS[entry.standing]}>{entry.standing_text}</span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The model under review">
          {form === undefined || chosen === undefined ? (
            <div className="pane-body">
              <p className="pane-empty">Choose a model.</p>
            </div>
          ) : (
            <>
              <form className="pane-body" onSubmit={review} aria-labelledby="model-form-title">
                <h2 id="model-form-title">
                  {KIND_LABEL[chosen.kind]}: {chosen.name}
                </h2>
                <p className="hint">
                  Owned by {chosen.owner}. Version {chosen.version} saved by {chosen.saved_by} at {chosen.saved_at}.
                </p>
                <div className="fields">
                  <label>
                    Outcome
                    <select id="model-outcome" value={form.outcome} onChange={(event) => edit({ outcome: event.target.value as ReviewOutcome | "" })}>
                      <option value="">Choose</option>
                      <option value="approved">{OUTCOME_LABEL.approved}</option>
                      <option value="changes_needed">{OUTCOME_LABEL.changes_needed}</option>
                    </select>
                  </label>
                  <label className="wide">
                    Note
                    <textarea value={form.note} onChange={(event) => edit({ note: event.target.value })} rows={4} />
                  </label>
                </div>
                <div className="actions">
                  <button type="submit" className="primary" disabled={busy || incomplete}>
                    Record review of version {chosen.version}
                  </button>
                </div>
              </form>
              <div className="pane-body">
                <h2 id="model-reviews-title">
                  Reviews <span className="count">{chosen.reviews.length}</span>
                </h2>
                {chosen.reviews.length === 0 ? <p className="pane-empty">No review yet.</p> : null}
              </div>
              {chosen.reviews.length === 0 ? null : (
                <table aria-labelledby="model-reviews-title">
                  <thead>
                    <tr>
                      <th scope="col" className="amount">
                        Version
                      </th>
                      <th scope="col">Outcome</th>
                      <th scope="col">Note</th>
                      <th scope="col">By</th>
                      <th scope="col">At</th>
                    </tr>
                  </thead>
                  <tbody>
                    {chosen.reviews.map((item) => (
                      <tr key={item.review_no}>
                        <th scope="row" className="amount">
                          {item.model_version}
                        </th>
                        <td>
                          <span className={OUTCOME_CLASS[item.outcome]}>{OUTCOME_LABEL[item.outcome]}</span>
                        </td>
                        <td>{item.note}</td>
                        <td>{item.reviewed_by}</td>
                        <td>{item.reviewed_at}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </>
          )}
        </aside>
      </div>
    </main>
  );
}
