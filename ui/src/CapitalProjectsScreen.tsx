import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { CapitalProjectView } from "./generated/CapitalProjectView";
import type { CapitalProjectsView } from "./generated/CapitalProjectsView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The kernel refuses more periods than this.
const MOST_PERIODS = 51;

// A project as the person types it: the rate and every cash flow are text the kernel reads.
type Form = {
  projectId: string | null;
  version: number | undefined;
  name: string;
  discountRate: string;
  flows: string[];
  enabled: boolean;
};

function freshForm(): Form {
  return { projectId: null, version: undefined, name: "", discountRate: "", flows: ["", ""], enabled: true };
}

function formOf(project: CapitalProjectView): Form {
  return {
    projectId: project.project_id,
    version: project.version,
    name: project.name,
    discountRate: project.discount_rate,
    flows: project.flows,
    enabled: project.enabled,
  };
}

// The projects and their ranking, read on activation and again when asked.
function useProjects(active: boolean) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [view, setView] = useState<CapitalProjectsView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const load = useCallback(async () => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "list_capital_projects", args: {} }, "capital_projects");
    if (turn !== asked.current) {
      return;
    }
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return;
    }
    setView(reply.value);
  }, []);

  useEffect(() => {
    if (active) {
      void load();
    }
  }, [active, load]);

  return { view, notice, setNotice, load };
}

// The Project appraisal screen: each project's cash flows and discount rate,
// with the kernel's appraisal of the saved version. A save adds a version.
// Nothing here posts or drafts. Every figure is the kernel's text; the screen
// computes none of them.
export function CapitalProjectsScreen({ active, titleId }: ScreenProps) {
  const { view, notice, setNotice, load } = useProjects(active);
  const [form, setForm] = useState<Form>(freshForm);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const edit = (changes: Partial<Form>) => setForm((current) => ({ ...current, ...changes }));

  const incomplete = form.name.trim() === "" || form.discountRate.trim() === "";

  const save = async (event: FormEvent) => {
    event.preventDefault();
    if (incomplete || inFlight.current) {
      return;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send(
        {
          command: "save_capital_project",
          args: {
            project_id: form.projectId,
            name: form.name,
            discount_rate: form.discountRate,
            flows: form.flows,
            enabled: form.enabled,
          },
        },
        "capital_project",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.projectId !== null && reply.value.version === form.version;
      setForm(formOf(reply.value));
      setNotice({
        kind: "done",
        text: unchanged
          ? `Nothing changed; ${reply.value.name} stays at version ${reply.value.version}.`
          : `Saved ${reply.value.name}, version ${reply.value.version}. Nothing is posted.`,
      });
      await load();
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const startNew = () => {
    setForm(freshForm());
    document.getElementById("capital-name")?.focus();
  };

  const choose = (project: CapitalProjectView) => {
    setForm(formOf(project));
    setNotice({ kind: "done", text: `Loaded ${project.name} into the form.` });
    document.getElementById("capital-name")?.focus();
  };

  const projects = view?.projects ?? [];
  // The appraisal is of the saved version, not of what is typed.
  const chosen = projects.find((project) => project.project_id === form.projectId);

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Project appraisal
        </h1>
        <button type="button" className="primary" onClick={startNew}>
          New project
        </button>
      </header>
      <p className="summary">An appraisal is held beside the books. Nothing is posted.</p>
      <Notices notice={notice} />

      {chosen === undefined ? null : (
        <dl className="stats" aria-label={`The appraisal of ${chosen.name}, version ${chosen.version}`}>
          <div className="stat stat-key">
            <dt>Net present value</dt>
            <dd>{chosen.npv.value}</dd>
          </div>
          <div className="stat">
            <dt>Internal rate of return</dt>
            <dd>{chosen.irr.value}</dd>
          </div>
          <div className="stat">
            <dt>Payback</dt>
            <dd>{chosen.payback.value}</dd>
          </div>
          <div className="stat">
            <dt>Profitability index</dt>
            <dd>{chosen.profitability_index.value}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="capital-projects-title">
          <div className="pane-body">
            <h2 id="capital-projects-title">
              Projects <span className="count">{projects.length}</span>
            </h2>
            {view !== undefined && projects.length === 0 ? (
              <p className="pane-empty">No projects yet. Record the first one in the form.</p>
            ) : null}
          </div>
          {projects.length === 0 ? null : (
            <table aria-labelledby="capital-projects-title">
              <thead>
                <tr>
                  <th scope="col">Project</th>
                  <th scope="col" className="amount">
                    NPV
                  </th>
                  <th scope="col" className="amount">
                    IRR
                  </th>
                  <th scope="col">Switched</th>
                </tr>
              </thead>
              <tbody>
                {projects.map((project) => (
                  <tr
                    key={project.project_id}
                    tabIndex={0}
                    className={project.project_id === form.projectId ? "row-action row-current" : "row-action"}
                    aria-label={`Project ${project.name}: net present value ${project.npv.value}, internal rate of return ${project.irr.value}. Press Enter to load it into the form and show its results.`}
                    onClick={() => choose(project)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        choose(project);
                      }
                    }}
                  >
                    <th scope="row">{project.name}</th>
                    <td className="amount">{project.npv.value}</td>
                    <td className="amount">{project.irr.value}</td>
                    <td>
                      {project.enabled ? (
                        <span className="status status-pass">On</span>
                      ) : (
                        <span className="status status-pending">Off</span>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The project in the form">
          <form className="pane-body" onSubmit={(event) => void save(event)} aria-labelledby="capital-form-title">
            <h2 id="capital-form-title">
              {form.projectId === null ? "New project" : form.name}
              {form.version === undefined ? null : (
                <>
                  {" "}
                  <span className="count">{form.version}</span>
                </>
              )}
            </h2>
            <div className="fields">
              <label className="wide">
                Name
                <input id="capital-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
              </label>
              <label>
                Discount rate %
                <input
                  className="amount"
                  value={form.discountRate}
                  onChange={(event) => edit({ discountRate: event.target.value })}
                  autoComplete="off"
                  inputMode="decimal"
                  required
                />
              </label>
              <label className="inline">
                <input type="checkbox" checked={form.enabled} onChange={(event) => edit({ enabled: event.target.checked })} />
                Switched on
              </label>
            </div>
            <table aria-label="Cash flow of each period">
              <thead>
                <tr>
                  <th scope="col">Period</th>
                  <th scope="col" className="amount">
                    Amount
                  </th>
                  <th scope="col">
                    <span className="visually-hidden">Remove</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {form.flows.map((flow, index) => (
                  // The period is the row's place, so the place is its key.
                  <tr key={index}>
                    <th scope="row">{index}</th>
                    <td className="amount">
                      <input
                        className="amount"
                        value={flow}
                        onChange={(event) => edit({ flows: form.flows.map((old, at) => (at === index ? event.target.value : old)) })}
                        autoComplete="off"
                        inputMode="decimal"
                        aria-label={`Amount of period ${index}`}
                        aria-describedby="capital-outlay-hint"
                      />
                    </td>
                    <td>
                      {index === 0 || form.flows.length === 2 ? null : (
                        <button
                          type="button"
                          aria-label={`Remove period ${index}`}
                          onClick={() => edit({ flows: form.flows.filter((_, at) => at !== index) })}
                        >
                          Remove
                        </button>
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <p id="capital-outlay-hint" className="hint">
              Period 0 is the outlay, entered as a negative amount.
            </p>
            <div className="actions">
              <button type="button" onClick={() => edit({ flows: [...form.flows, ""] })} disabled={form.flows.length >= MOST_PERIODS}>
                Add year
              </button>
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as a new version
              </button>
            </div>
          </form>
          {chosen === undefined ? null : (
            <>
              <div className="pane-body">
                <h2 id="capital-results-title">
                  Results <span className="count">{chosen.version}</span>
                </h2>
                <p className="hint">{chosen.npv.basis}</p>
                <p className="hint">{chosen.irr.basis}</p>
                <p className="hint">{chosen.payback.basis}</p>
                <p className="hint">{chosen.profitability_index.basis}</p>
              </div>
              <table aria-labelledby="capital-results-title">
                <thead>
                  <tr>
                    <th scope="col">Period</th>
                    <th scope="col" className="amount">
                      Cash flow
                    </th>
                    <th scope="col" className="amount">
                      Factor
                    </th>
                    <th scope="col" className="amount">
                      Present value
                    </th>
                    <th scope="col" className="amount">
                      Cumulative
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {chosen.table.map((row) => (
                    <tr key={row.period}>
                      <th scope="row">{row.period}</th>
                      <td className="amount">{row.cash_flow}</td>
                      <td className="amount">{row.factor}</td>
                      <td className="amount">{row.present_value}</td>
                      <td className="amount">{row.cumulative}</td>
                    </tr>
                  ))}
                  <tr className="total-line">
                    <th scope="row" colSpan={3}>
                      Net present value
                    </th>
                    <td className="amount">{chosen.npv.value}</td>
                    <td />
                  </tr>
                </tbody>
              </table>
            </>
          )}
        </aside>
      </div>
    </main>
  );
}

// The Ranked projects screen: the switched-on projects in the kernel's order.
// Read-only; the rank and every figure are the kernel's.
export function CapitalAllocationScreen({ active, titleId }: ScreenProps) {
  const { view, notice } = useProjects(active);
  const ranking = view?.ranking ?? [];

  return (
    <main className="screen" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Ranked projects
        </h1>
      </header>
      <p className="summary">Switched-on projects, by profitability index, then net present value.</p>
      <Notices notice={notice} />
      {view === undefined ? null : ranking.length === 0 ? (
        <p className="pane-empty">No project is switched on.</p>
      ) : (
        <table aria-labelledby={titleId}>
          <thead>
            <tr>
              <th scope="col">Rank</th>
              <th scope="col">Project</th>
              <th scope="col" className="amount">
                Profitability index
              </th>
              <th scope="col" className="amount">
                NPV
              </th>
              <th scope="col" className="amount">
                IRR
              </th>
            </tr>
          </thead>
          <tbody>
            {ranking.map((row) => (
              <tr key={row.project_id}>
                <td>{row.rank}</td>
                <th scope="row">{row.name}</th>
                <td className="amount">{row.profitability_index}</td>
                <td className="amount">{row.npv}</td>
                <td className="amount">{row.irr}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </main>
  );
}
