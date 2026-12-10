import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { AccountRecord } from "./generated/AccountRecord";
import type { SkillDirection } from "./generated/SkillDirection";
import type { SkillRule } from "./generated/SkillRule";
import type { SkillRunView } from "./generated/SkillRunView";
import type { SkillView } from "./generated/SkillView";
import type { TaxCodeRecord } from "./generated/TaxCodeRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

const DIRECTIONS: { value: SkillDirection; label: string }[] = [
  { value: "any", label: "Any" },
  { value: "money_in", label: "Money in" },
  { value: "money_out", label: "Money out" },
];

// account_id "" means the person has not chosen yet; Save stays off until they do.
const EMPTY_RULE: SkillRule = { contains: "", direction: "any", account_id: "", tax_code_id: null, because: "", enabled: true };

type Form = { skillId: string | null; version: number | undefined; name: string; rules: SkillRule[] };

const EMPTY_FORM: Form = { skillId: null, version: undefined, name: "", rules: [EMPTY_RULE] };

function formOf(skill: SkillView): Form {
  return { skillId: skill.skill_id, version: skill.version, name: skill.name, rules: skill.rules };
}

// The Treatment skills screen: rules a person wrote (when a bank narrative
// contains a text, propose an account and tax code, because of a stated
// reason). A save adds a version. A run only makes proposals for the Proposals
// screen; nothing here posts. Every count is the kernel's or a list's length.
export function TreatmentSkillsScreen({ active, titleId }: ScreenProps) {
  const [skills, setSkills] = useState<SkillView[]>([]);
  const [accounts, setAccounts] = useState<AccountRecord[]>([]);
  const [taxCodes, setTaxCodes] = useState<TaxCodeRecord[]>([]);
  const [form, setForm] = useState<Form>(EMPTY_FORM);
  const [run, setRun] = useState<SkillRunView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const [skillReply, accountReply, taxReply] = await Promise.all([
      send({ command: "list_skills", args: {} }, "skill_list"),
      send({ command: "list_accounts", args: {} }, "account_list"),
      send({ command: "list_tax_codes", args: {} }, "tax_code_list"),
    ]);
    if (skillReply.ok) {
      setSkills(skillReply.value.skills);
    } else {
      setNotice({ kind: "refused", code: skillReply.code, detail: skillReply.detail });
    }
    if (accountReply.ok) {
      setAccounts(accountReply.value.filter((account) => !account.flags.includes("control_bank")));
    }
    if (taxReply.ok) {
      setTaxCodes(taxReply.value);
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

  const editRule = (at: number, changes: Partial<SkillRule>) =>
    setForm((current) => ({
      ...current,
      rules: current.rules.map((rule, index) => (index === at ? { ...rule, ...changes } : rule)),
    }));

  const incomplete =
    form.name.trim() === "" ||
    form.rules.some((rule) => rule.contains.trim() === "" || rule.because.trim() === "" || rule.account_id === "");

  const save = (event: FormEvent) => {
    event.preventDefault();
    if (incomplete) {
      return;
    }
    void guarded(async () => {
      const reply = await send({ command: "save_skill", args: { skill_id: form.skillId, name: form.name, rules: form.rules } }, "skill");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      // A save equal to the latest version writes nothing: the kernel answers with that version.
      const unchanged = form.skillId !== null && reply.value.version === form.version;
      setForm(formOf(reply.value));
      if (unchanged) {
        setNotice({ kind: "done", text: `Nothing changed; skill ${reply.value.name} stays at version ${reply.value.version}.` });
      } else {
        // The counts of an earlier run belong to the earlier version.
        setRun(undefined);
        setNotice({ kind: "done", text: `Saved skill ${reply.value.name}, version ${reply.value.version}. Nothing is posted.` });
      }
      await reload();
    });
  };

  const propose = (dryRun: boolean) =>
    guarded(async () => {
      const reply = await send({ command: "propose_from_skills", args: { dry_run: dryRun } }, "skill_run");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setRun(reply.value);
      setNotice({
        kind: "done",
        text: reply.value.dry_run
          ? `Dry run over ${reply.value.open_lines} open bank line(s). Nothing was written.`
          : `Made ${reply.value.proposals.length} proposal(s). Nothing is posted until a person approves each one on the Proposals screen.`,
      });
    });

  const startNew = () => {
    setForm(EMPTY_FORM);
    document.getElementById("skill-name")?.focus();
  };

  const load = (skill: SkillView) => {
    setForm(formOf(skill));
    setNotice({ kind: "done", text: `Loaded skill ${skill.name} into the form.` });
    document.getElementById("skill-name")?.focus();
  };

  // A rule keeps an account or tax code that was retired after it was written.
  const accountOptions = (chosen: string) =>
    accounts
      .filter((account) => account.active || account.account_id === chosen)
      .map((account) => (
        <option key={account.account_id} value={account.account_id}>
          {account.code} {account.name}
        </option>
      ));
  const taxOptions = (chosen: string | null) =>
    taxCodes
      .filter((code) => code.state === "active" || code.tax_code_id === chosen)
      .map((code) => (
        <option key={code.tax_code_id} value={code.tax_code_id}>
          {code.name} ({code.rate})
        </option>
      ));

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Treatment skills
        </h1>
        <button type="button" onClick={() => void propose(true)} disabled={busy}>
          Dry run
        </button>
        <button type="button" className="primary" onClick={() => void propose(false)} disabled={busy}>
          Propose codings for review
        </button>
        <p>Nothing is posted.</p>
      </header>
      <p className="summary">
        Rules a person wrote: when a bank line&apos;s narrative contains a text, propose an account and tax code, for a
        stated reason. A skill only proposes; a person approves every posting. Skill packs and learning from corrections
        are not in this version.
      </p>
      <Notices notice={notice} />

      {run === undefined ? null : (
        <dl className="stats" aria-label={run.dry_run ? "What the dry run found" : "What the run made"}>
          <div className="stat">
            <dt>Open bank lines</dt>
            <dd>{run.open_lines}</dd>
          </div>
          <div className="stat stat-key">
            <dt>{run.dry_run ? "Would be proposed" : "Proposed"}</dt>
            <dd>{run.proposed_lines}</dd>
          </div>
          <div className="stat">
            <dt>No rule covers</dt>
            <dd>{run.uncovered}</dd>
          </div>
          <div className="stat">
            <dt>Contradictions</dt>
            <dd>{run.contradictions.length}</dd>
          </div>
        </dl>
      )}

      <div className="workbench">
        <section className="pane" aria-labelledby="skills-title">
          <div className="pane-body">
            <h2 id="skills-title">
              Skills <span className="count">{skills.length}</span>
            </h2>
            {skills.length === 0 ? <p className="pane-empty">No skills yet. Write the first one in the form.</p> : null}
            <div className="actions">
              <button type="button" onClick={startNew}>
                New skill
              </button>
            </div>
          </div>
          {skills.length === 0 ? null : (
            <table aria-labelledby="skills-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Version</th>
                  <th scope="col">Rules</th>
                </tr>
              </thead>
              <tbody>
                {skills.map((skill) => (
                  <tr
                    key={skill.skill_id}
                    tabIndex={0}
                    className={skill.skill_id === form.skillId ? "row-action row-current" : "row-action"}
                    aria-label={`Skill ${skill.name}. Press Enter to load it into the form.`}
                    onClick={() => load(skill)}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        load(skill);
                      }
                    }}
                  >
                    <th scope="row">{skill.name}</th>
                    <td>{skill.version}</td>
                    <td>{skill.rules.length}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          {run === undefined || run.covered.length === 0 ? null : (
            <>
              <div className="pane-body">
                <h2 id="skill-covered-title">
                  {run.dry_run ? "Would be proposed, by rule" : "Proposed, by rule"} <span className="count">{run.covered.length}</span>
                </h2>
              </div>
              <table aria-labelledby="skill-covered-title">
                <thead>
                  <tr>
                    <th scope="col">Skill</th>
                    <th scope="col">Rule</th>
                    <th scope="col">Bank lines</th>
                  </tr>
                </thead>
                <tbody>
                  {run.covered.map((coverage) => (
                    <tr key={coverage.rule_id}>
                      <th scope="row">{coverage.skill_name}</th>
                      <td>{coverage.rule_no}</td>
                      <td>{coverage.lines}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </>
          )}
          {run === undefined || run.contradictions.length === 0 ? null : (
            <>
              <div className="pane-body">
                <h2 id="skill-contradictions-title">
                  Contradictions <span className="count">{run.contradictions.length}</span>
                </h2>
                <p className="summary">Rules with different codings match these lines, so nothing is proposed for them.</p>
              </div>
              <table aria-labelledby="skill-contradictions-title">
                <thead>
                  <tr>
                    <th scope="col">Date</th>
                    <th scope="col">Bank narrative</th>
                    <th scope="col">Rules</th>
                  </tr>
                </thead>
                <tbody>
                  {run.contradictions.map((line) => (
                    <tr key={line.line_id}>
                      <th scope="row">{line.date}</th>
                      <td className="narrative">{line.description}</td>
                      <td>{line.rule_ids.join(", ")}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The skill in the form">
          <form className="pane-body" onSubmit={save} aria-labelledby="skill-form-title">
            <h2 id="skill-form-title">{form.skillId === null ? "New skill" : `Skill ${form.name}, version ${form.version}`}</h2>
            <div className="fields">
              <label className="wide">
                Name
                <input id="skill-name" value={form.name} onChange={(event) => setForm({ ...form, name: event.target.value })} autoComplete="off" required />
              </label>
            </div>
            {form.rules.map((rule, index) => {
              // A rule's number is its place in the saved version, as the kernel counts it.
              const ruleNo = String(index + 1);
              const coverage = run?.covered.find((entry) => entry.rule_id === `skill:${form.skillId}:${form.version}:${ruleNo}`);
              return (
                <fieldset key={ruleNo}>
                  <legend>
                    Rule {ruleNo}
                    {coverage === undefined ? null : (
                      <>
                        {" "}
                        <span className="count">{coverage.lines}</span> bank line(s)
                      </>
                    )}
                  </legend>
                  <div className="fields">
                    <label className="wide">
                      When the narrative contains
                      <input value={rule.contains} onChange={(event) => editRule(index, { contains: event.target.value })} autoComplete="off" required />
                    </label>
                    <label>
                      Direction
                      <select value={rule.direction} onChange={(event) => editRule(index, { direction: event.target.value as SkillDirection })}>
                        {DIRECTIONS.map((direction) => (
                          <option key={direction.value} value={direction.value}>
                            {direction.label}
                          </option>
                        ))}
                      </select>
                    </label>
                    <label>
                      Then propose account
                      <select value={rule.account_id} onChange={(event) => editRule(index, { account_id: event.target.value })} required>
                        <option value="">Choose an account</option>
                        {accountOptions(rule.account_id)}
                      </select>
                    </label>
                    <label>
                      Tax code
                      <select
                        value={rule.tax_code_id ?? ""}
                        onChange={(event) => editRule(index, { tax_code_id: event.target.value === "" ? null : event.target.value })}
                      >
                        <option value="">No tax code</option>
                        {taxOptions(rule.tax_code_id)}
                      </select>
                    </label>
                    <label className="wide">
                      Because
                      <input value={rule.because} onChange={(event) => editRule(index, { because: event.target.value })} autoComplete="off" required />
                    </label>
                    <label className="inline">
                      <input type="checkbox" checked={rule.enabled} onChange={(event) => editRule(index, { enabled: event.target.checked })} />
                      On
                    </label>
                  </div>
                  {form.rules.length > 1 ? (
                    <div className="actions">
                      <button
                        type="button"
                        aria-label={`Remove rule ${ruleNo}`}
                        onClick={() => setForm({ ...form, rules: form.rules.filter((_, at) => at !== index) })}
                      >
                        Remove rule
                      </button>
                    </div>
                  ) : null}
                </fieldset>
              );
            })}
            <div className="actions">
              <button type="button" onClick={() => setForm({ ...form, rules: [...form.rules, EMPTY_RULE] })}>
                Add rule
              </button>
              <button type="submit" className="primary" disabled={busy || incomplete}>
                Save as new version
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
