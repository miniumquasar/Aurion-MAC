import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { BenchmarkRecord } from "./generated/BenchmarkRecord";
import type { BenchmarksView } from "./generated/BenchmarksView";
import type { FiscalYearRecord } from "./generated/FiscalYearRecord";
import type { RatioLine } from "./generated/RatioLine";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { REFUSALS } from "./RatiosScreen";

// A ratio row as the person types it; the key only tells the rows apart.
type Row = { key: string; ratioId: string; lower: string; median: string; upper: string };

function blankRow(): Row {
  return { key: crypto.randomUUID(), ratioId: "", lower: "", median: "", upper: "" };
}

type Form = {
  benchmarkId: string | null;
  version: number | undefined;
  name: string;
  source: string;
  licence: string;
  year: string;
  rows: Row[];
};

function freshForm(): Form {
  return { benchmarkId: null, version: undefined, name: "", source: "", licence: "", year: "", rows: [blankRow()] };
}

function formOf(record: BenchmarkRecord): Form {
  return {
    benchmarkId: record.benchmark_id,
    version: record.version,
    name: record.name,
    source: record.set.source,
    licence: record.set.licence,
    year: record.set.year,
    rows: record.set.rows.map((row) => ({ key: crypto.randomUUID(), ratioId: row.ratio_id, lower: row.lower, median: row.median, upper: row.upper })),
  };
}

// The words BoardPack shows for a ratio the books cannot give.
function notComputed(ratio: RatioLine | undefined): string {
  if (ratio === undefined) {
    return "Not computed.";
  }
  return `Not computed. ${ratio.error === null ? "" : (REFUSALS[ratio.error] ?? ratio.error)}${ratio.classes.length > 0 ? ` ${ratio.classes.join(", ")}.` : ""}`;
}

// The Benchmarks screen: a peer data set typed from its licence, with the
// quartiles of each ratio, set against the book's ratios for a fiscal year. A
// save adds a version. Nothing here posts or drafts; every ratio, quartile and
// position is the kernel's text, and the screen computes none of them.
export function BenchmarksScreen({ active, titleId }: ScreenProps) {
  // Undefined until the kernel has answered, so an empty list is said only when it is one.
  const [years, setYears] = useState<FiscalYearRecord[] | undefined>(undefined);
  const [yearId, setYearId] = useState("");
  const [view, setView] = useState<BenchmarksView | undefined>(undefined);
  // The data set set against the book, and its version; a null version is the latest.
  const [pick, setPick] = useState<{ id: string | null; version: string | null }>({ id: null, version: null });
  // Bumped after a save, so the comparison is asked for again.
  const [saves, setSaves] = useState(0);
  const [form, setForm] = useState<Form>(freshForm);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const focusTarget = useRef<string | undefined>(undefined);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  const load = useCallback(async (fiscalYearId: string, benchmarkId: string | null, version: string | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "benchmarks", args: { fiscal_year_id: fiscalYearId, benchmark_id: benchmarkId, version } }, "benchmarks");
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
    if (!active) {
      return;
    }
    void (async () => {
      const list = await send({ command: "list_fiscal_years", args: {} }, "fiscal_year_list");
      if (!list.ok) {
        setNotice({ kind: "refused", code: list.code, detail: list.detail });
        return;
      }
      setYears(list.value.years);
      // The years come oldest first; the latest is the one chosen first.
      setYearId((current) => (current === "" ? (list.value.years.at(-1)?.fiscal_year_id ?? "") : current));
    })();
  }, [active]);

  useEffect(() => {
    if (active && yearId !== "") {
      void load(yearId, pick.id, pick.version);
    }
  }, [active, yearId, pick, saves, load]);

  useEffect(() => {
    if (focusTarget.current !== undefined) {
      document.getElementById(focusTarget.current)?.focus();
      focusTarget.current = undefined;
    }
  });

  const ratios = view?.ratios.ratios ?? [];
  const sets = view?.sets ?? [];
  const chosen = view?.chosen ?? null;

  const edit = (changes: Partial<Form>) => setForm((current) => ({ ...current, ...changes }));

  const editRow = (key: string, changes: Partial<Row>) =>
    setForm((current) => ({ ...current, rows: current.rows.map((row) => (row.key === key ? { ...row, ...changes } : row)) }));

  const addRow = () => {
    const row = blankRow();
    focusTarget.current = `benchmark-ratio-${row.key}`;
    setForm((current) => ({ ...current, rows: [...current.rows, row] }));
  };

  // Focus goes to the row that takes the removed one's place, or to the
  // Name field when none is left: never to the page body.
  const removeRow = (index: number) => {
    const removed = form.rows[index];
    if (removed === undefined) {
      return;
    }
    const neighbour = form.rows[index + 1] ?? form.rows[index - 1];
    focusTarget.current = neighbour === undefined ? "benchmark-name" : `benchmark-ratio-${neighbour.key}`;
    setForm((current) => ({ ...current, rows: current.rows.filter((row) => row.key !== removed.key) }));
  };

  const incomplete =
    form.name.trim() === "" ||
    form.source.trim() === "" ||
    form.licence.trim() === "" ||
    form.year.trim() === "" ||
    form.rows.length === 0 ||
    form.rows.some((row) => row.ratioId === "" || row.lower.trim() === "" || row.median.trim() === "" || row.upper.trim() === "");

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
          command: "save_benchmark",
          args: {
            benchmark_id: form.benchmarkId,
            name: form.name,
            set: {
              source: form.source,
              licence: form.licence,
              year: form.year.trim(),
              rows: form.rows.map((row) => ({ ratio_id: row.ratioId, lower: row.lower.trim(), median: row.median.trim(), upper: row.upper.trim() })),
            },
          },
        },
        "benchmark_saved",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.benchmarkId !== null && reply.value.version === form.version;
      setForm(formOf(reply.value));
      setNotice({
        kind: "done",
        text: unchanged
          ? `Nothing changed; ${reply.value.name} stays at version ${reply.value.version}.`
          : `Saved ${reply.value.name}, version ${reply.value.version}. Nothing is posted.`,
      });
      setPick({ id: reply.value.benchmark_id, version: null });
      setSaves((count) => count + 1);
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const startNew = () => {
    setForm(freshForm());
    document.getElementById("benchmark-name")?.focus();
  };

  const choose = (record: BenchmarkRecord) => {
    setForm(formOf(record));
    setPick({ id: record.benchmark_id, version: null });
    setNotice({ kind: "done", text: `Loaded ${record.name} into the form and set it against this book.` });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Benchmarks
        </h1>
        {years === undefined || years.length === 0 ? null : (
          <label className="page-head-field">
            Fiscal year
            <select
              value={yearId}
              disabled={busy}
              onChange={(event) => {
                setYearId(event.target.value);
                // The comparison shown and a refusal belong to the year they were asked for.
                setView(undefined);
                setNotice(NO_NOTICE);
              }}
            >
              {years.map((year) => (
                <option key={year.fiscal_year_id} value={year.fiscal_year_id}>
                  {year.start} to {year.end}
                </option>
              ))}
            </select>
          </label>
        )}
        {chosen === null || view === undefined ? null : (
          <label className="page-head-field">
            Version
            <select value={pick.version ?? view.versions[0] ?? ""} onChange={(event) => setPick((current) => ({ ...current, version: event.target.value }))}>
              {view.versions.map((version) => (
                <option key={version} value={version}>
                  {version}
                </option>
              ))}
            </select>
          </label>
        )}
      </header>
      <p className="summary">A peer data set typed from its licence, set against this book's ratios. Nothing is posted or drafted.</p>
      <Notices notice={notice} />
      {years !== undefined && years.length === 0 ? <p className="pane-empty">No fiscal year yet. Add one on the Periods and lock screen.</p> : null}

      {chosen === null || view === undefined ? null : (
        <dl className="stats" aria-label={`${chosen.name}, version ${chosen.version}, against ${view.from} to ${view.to}`}>
          <div className="stat stat-key">
            <dt>Data set</dt>
            <dd className="stat-words">{chosen.name}</dd>
          </div>
          <div className="stat">
            <dt>Version</dt>
            <dd>{chosen.version}</dd>
          </div>
          <div className="stat">
            <dt>Describes</dt>
            <dd>{chosen.set.year}</dd>
          </div>
          <div className="stat">
            <dt>Source</dt>
            <dd className="stat-words">{chosen.set.source}</dd>
          </div>
          <div className="stat">
            <dt>Book period</dt>
            <dd className="stat-words">
              {view.from} to {view.to}
            </dd>
          </div>
        </dl>
      )}

      {/* No fiscal year means no ratios to pick and no sets to list, so only the notice above shows. */}
      {view === undefined ? null : (
        <>
          <div className="workbench">
            <section className="pane" aria-labelledby="benchmark-sets-title">
              <div className="pane-body">
                <h2 id="benchmark-sets-title">
                  Data sets <span className="count">{sets.length}</span>
                </h2>
                {view !== undefined && sets.length === 0 ? <p className="pane-empty">No data sets yet. Type the first one in the form.</p> : null}
                <div className="actions">
                  <button type="button" onClick={startNew}>
                    New data set
                  </button>
                </div>
              </div>
              {sets.length === 0 ? null : (
                <table aria-labelledby="benchmark-sets-title">
                  <thead>
                    <tr>
                      <th scope="col">Name</th>
                      <th scope="col">Describes</th>
                      <th scope="col">Version</th>
                    </tr>
                  </thead>
                  <tbody>
                    {sets.map((record) => (
                      <tr
                        key={record.benchmark_id}
                        tabIndex={0}
                        className={record.benchmark_id === pick.id ? "row-action row-current" : "row-action"}
                        aria-label={`Data set ${record.name}, describes ${record.set.year}, version ${record.version}. Press Enter to load it into the form and set it against this book.`}
                        onClick={() => choose(record)}
                        onKeyDown={(event) => {
                          if (event.key === "Enter") {
                            event.preventDefault();
                            choose(record);
                          }
                        }}
                      >
                        <th scope="row">{record.name}</th>
                        <td>{record.set.year}</td>
                        <td>
                          <span className="count">{record.version}</span>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </section>

            <aside className="pane pane-detail" aria-label="The data set in the form">
              <form className="pane-body" onSubmit={(event) => void save(event)} aria-labelledby="benchmark-form-title">
                <h2 id="benchmark-form-title">
                  {form.benchmarkId === null ? "New data set" : form.name}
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
                    <input id="benchmark-name" value={form.name} onChange={(event) => edit({ name: event.target.value })} autoComplete="off" required />
                  </label>
                  <label className="wide">
                    Source
                    <input value={form.source} onChange={(event) => edit({ source: event.target.value })} autoComplete="off" required />
                  </label>
                  <label className="wide">
                    Licence note
                    <textarea value={form.licence} onChange={(event) => edit({ licence: event.target.value })} rows={3} required />
                  </label>
                  <label>
                    Year
                    <input value={form.year} onChange={(event) => edit({ year: event.target.value })} autoComplete="off" inputMode="numeric" required />
                  </label>
                </div>
                <table className="grid" aria-label="Ratio rows">
                  <thead>
                    <tr>
                      <th scope="col">Ratio</th>
                      <th scope="col" className="amount">
                        Lower quartile
                      </th>
                      <th scope="col" className="amount">
                        Median
                      </th>
                      <th scope="col" className="amount">
                        Upper quartile
                      </th>
                      <th scope="col">
                        <span className="visually-hidden">Remove</span>
                      </th>
                    </tr>
                  </thead>
                  <tbody>
                    {form.rows.map((row, index) => (
                      <tr key={row.key}>
                        <td>
                          <select
                            id={`benchmark-ratio-${row.key}`}
                            value={row.ratioId}
                            onChange={(event) => editRow(row.key, { ratioId: event.target.value })}
                            aria-label={`Ratio of row ${index + 1}`}
                          >
                            <option value="">Choose a ratio</option>
                            {ratios
                              .filter((ratio) => ratio.id === row.ratioId || !form.rows.some((other) => other.ratioId === ratio.id))
                              .map((ratio) => (
                                <option key={ratio.id} value={ratio.id}>
                                  {ratio.name}
                                </option>
                              ))}
                          </select>
                        </td>
                        <td>
                          <input
                            className="amount"
                            value={row.lower}
                            onChange={(event) => editRow(row.key, { lower: event.target.value })}
                            autoComplete="off"
                            inputMode="decimal"
                            aria-label={`Lower quartile of row ${index + 1}`}
                            aria-describedby="benchmark-quartile-hint"
                          />
                        </td>
                        <td>
                          <input
                            className="amount"
                            value={row.median}
                            onChange={(event) => editRow(row.key, { median: event.target.value })}
                            autoComplete="off"
                            inputMode="decimal"
                            aria-label={`Median of row ${index + 1}`}
                            aria-describedby="benchmark-quartile-hint"
                          />
                        </td>
                        <td>
                          <input
                            className="amount"
                            value={row.upper}
                            onChange={(event) => editRow(row.key, { upper: event.target.value })}
                            autoComplete="off"
                            inputMode="decimal"
                            aria-label={`Upper quartile of row ${index + 1}`}
                            aria-describedby="benchmark-quartile-hint"
                          />
                        </td>
                        <td>
                          <button type="button" aria-label={`Remove row ${index + 1}`} onClick={() => removeRow(index)}>
                            Remove
                          </button>
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
                <div className="actions">
                  <button type="button" onClick={addRow} disabled={form.rows.length >= ratios.length}>
                    Add ratio
                  </button>
                  <button type="submit" className="primary" disabled={busy || incomplete}>
                    Save as a new version
                  </button>
                </div>
                <p id="benchmark-quartile-hint" className="hint">
                  Type quartiles as the Ratios screen shows them: times; days for receivable and payable days; margins as a fraction (0.35 is 35%). Up to two
                  decimals.
                </p>
              </form>
            </aside>
          </div>

          <section className="pane" aria-labelledby="benchmark-comparison-title">
            <div className="pane-body">
              <h2 id="benchmark-comparison-title">Comparison</h2>
              {chosen === null ? <p className="pane-empty">Choose a data set to set it against this book.</p> : null}
            </div>
            {chosen === null || view === undefined ? null : (
              <table aria-labelledby="benchmark-comparison-title">
                <thead>
                  <tr>
                    <th scope="col">Ratio</th>
                    <th scope="col" className="amount">
                      This book
                    </th>
                    <th scope="col" className="amount">
                      Lower quartile
                    </th>
                    <th scope="col" className="amount">
                      Median
                    </th>
                    <th scope="col" className="amount">
                      Upper quartile
                    </th>
                    <th scope="col">Position</th>
                  </tr>
                </thead>
                <tbody>
                  {view.lines.map((line) => (
                    <tr key={line.ratio_id}>
                      <th scope="row">{line.ratio_name}</th>
                      <td className="amount">{line.book ?? notComputed(ratios.find((ratio) => ratio.id === line.ratio_id))}</td>
                      <td className="amount">{line.lower}</td>
                      <td className="amount">{line.median}</td>
                      <td className="amount">{line.upper}</td>
                      <td>
                        <span className={line.position === "Not computable" ? "status status-pending" : "status"}>{line.position}</span>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </section>
        </>
      )}
    </main>
  );
}
