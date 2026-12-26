import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send, today } from "./channel";
import type { CalendarPeriodView } from "./generated/CalendarPeriodView";
import type { DriftDocumentView } from "./generated/DriftDocumentView";
import type { PackInfoView } from "./generated/PackInfoView";
import type { PackView } from "./generated/PackView";
import type { RuleVersionView } from "./generated/RuleVersionView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { useAppState } from "./session";

// The rate on a version, or its words when it is a tombstone or has no rate.
function rateOf(version: RuleVersionView): string {
  if (version.tombstone) {
    return "No longer in force";
  }
  try {
    const payload: unknown = JSON.parse(version.payload);
    if (typeof payload === "object" && payload !== null && "rate" in payload && typeof payload.rate === "string") {
      return payload.rate;
    }
  } catch {
    // The payload is shown as text below.
  }
  return version.payload;
}

function versionId(version: RuleVersionView): string {
  return `${version.cartridge_id}/${version.pack_version}/${version.rule_id}/V${version.version}`;
}

// The Packs and rates screen: load a signed pack from disk, see what the
// installed packs hold, and, in a vault, see the rule version in force on a
// date, set the cartridge's configuration values and upgrade the pin set.
// Installing a pack changes no vault; only the Owner's upgrade pins one.
export function PacksScreen({ active, titleId }: ScreenProps) {
  const { session } = useAppState();
  const inVault = session !== undefined;
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [path, setPath] = useState("");
  const [packs, setPacks] = useState<PackView[]>([]);
  const [info, setInfo] = useState<PackInfoView | undefined>(undefined);
  const [ruleId, setRuleId] = useState("");
  const [onDate, setOnDate] = useState(today());
  const [inForce, setInForce] = useState<{ date: string; pinSet: number; versions: RuleVersionView[] } | undefined>(undefined);
  const [allVersions, setAllVersions] = useState<RuleVersionView[]>([]);
  const [periodsDate, setPeriodsDate] = useState(today());
  const [periods, setPeriods] = useState<{ date: string; list: CalendarPeriodView[] } | undefined>(undefined);
  const [driftPrevious, setDriftPrevious] = useState("1");
  const [driftCurrent, setDriftCurrent] = useState("2");
  const [drift, setDrift] = useState<DriftDocumentView[] | undefined>(undefined);
  const [settingCartridge, setSettingCartridge] = useState("");
  const [settingKey, setSettingKey] = useState("");
  const [settingValue, setSettingValue] = useState("");
  const [exitDate, setExitDate] = useState("");
  const exitKey = useRef(crypto.randomUUID());
  // Which list the left pane shows; a view choice only.
  const [tab, setTab] = useState<"packs" | "rules" | "drift">("packs");
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const listed = await send({ command: "list_packs", args: {} }, "pack_list");
    if (listed.ok) {
      setPacks(listed.value);
    } else {
      setNotice({ kind: "refused", code: listed.code, detail: listed.detail });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  // One command at a time: a second press while one is running does nothing.
  const once = async (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    try {
      await work();
    } finally {
      inFlight.current = false;
    }
  };

  const install = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send({ command: "install_pack", args: { path: path.trim() } }, "pack_view");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({
        kind: "done",
        text: `Installed ${reply.value.cartridge_id} pack version ${reply.value.pack_version}. No vault was changed.`,
      });
      setPath("");
      await reload();
    });
  };

  const showInfo = (pack: PackView) => {
    void once(async () => {
      const reply = await send(
        { command: "pack_info", args: { cartridge_id: pack.cartridge_id, pack_version: pack.pack_version } },
        "pack_info",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setInfo(reply.value);
      setSettingCartridge(reply.value.cartridge_id);
    });
  };

  const pin = (pack: PackView) => {
    void once(async () => {
      const reply = await send(
        { command: "pin_pack_set", args: { packs: [{ cartridge_id: pack.cartridge_id, pack_version: pack.pack_version }] } },
        "pin_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({
        kind: "done",
        text: `The vault now pins ${pack.cartridge_id} pack version ${pack.pack_version} (pin set ${reply.value.pin_set_id}).`,
      });
      setInForce(undefined);
      setAllVersions([]);
      setPeriods(undefined);
    });
  };

  const lookUp = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const rule = ruleId.trim();
      const found = await send({ command: "rule_in_force", args: { rule_ids: [rule], date: onDate } }, "rule_version_set");
      if (!found.ok) {
        setInForce(undefined);
        setNotice({ kind: "refused", code: found.code, detail: found.detail });
      } else {
        setInForce({ date: found.value.date, pinSet: found.value.pin_set_id, versions: found.value.versions });
        setNotice({ kind: "done", text: `The rule version in force on ${found.value.date} is shown below.` });
      }
      const every = await send({ command: "list_rule_versions", args: { rule_id: rule } }, "rule_version_list");
      setAllVersions(every.ok ? every.value.versions : []);
    });
  };

  // The return periods of the pinned pack that end in the year of a day, each with the day
  // its return is due. Nothing is stored: the pack and the vault's settings give them.
  const showPeriods = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const date = periodsDate.trim();
      const found = await send({ command: "statutory_calendar", args: { date } }, "statutory_calendar");
      if (!found.ok) {
        setPeriods(undefined);
        setNotice({ kind: "refused", code: found.code, detail: found.detail });
        return;
      }
      setPeriods({ date, list: found.value });
      setNotice({ kind: "done", text: `The return periods of the year of ${date} are shown below.` });
    });
  };

  const saveSetting = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send(
        {
          command: "save_vault_setting",
          args: {
            change: {
              kind: "cartridge_setting",
              cartridge_id: settingCartridge.trim(),
              key: settingKey.trim(),
              value: settingValue,
            },
          },
        },
        "master_data_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({ kind: "done", text: `Saved ${settingKey.trim()} for ${settingCartridge.trim()}.` });
      // A setting can move the periods: the list shown is cleared, not left stale.
      setPeriods(undefined);
    });
  };

  // The guided exit from the VAT cash accounting scheme (AC23): on the last day of a VAT period
  // the kernel brings all outstanding VAT into that period's return, then sets the scheme to
  // standard. A plain setting change away from cash is refused by the UK cartridge.
  const exitCash = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send(
        { command: "exit_cash_scheme", args: { exit_date: exitDate.trim(), idempotency_key: exitKey.current } },
        "cash_exit",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      exitKey.current = crypto.randomUUID();
      setPeriods(undefined);
      setNotice({
        kind: "done",
        text: `Left the cash accounting scheme on ${reply.value.exit_date}: ${reply.value.releases} release document(s) brought the outstanding VAT into that period's return. The scheme is now standard.`,
      });
    });
  };

  // The drift report: the posted documents that would price differently under the newer pin
  // set. It changes nothing; only the Owner may read it (S10).
  const showDrift = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send(
        {
          command: "drift_report",
          args: { previous_pin_set: driftPrevious, current_pin_set: driftCurrent },
        },
        "drift_report",
      );
      if (!reply.ok) {
        setDrift(undefined);
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setDrift(reply.value.documents);
      setNotice({ kind: "done", text: `${reply.value.documents.length} posted document(s) would price differently. Nothing was changed.` });
    });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Packs and rates
        </h1>
        <span className={inVault ? "status status-pass" : "status status-pending"}>{inVault ? "Vault open" : "No vault open"}</span>
      </header>
      <p className="summary">
        A pack is a signed file that carries a country&apos;s chart of accounts, rates and rules. Installing one changes no
        vault: only the Owner pins it to a vault. An unsigned or changed pack is refused whole, with its code.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-label="Packs, rule versions and drift">
          <div className="tabs" role="tablist" aria-label="Lists">
            <button type="button" role="tab" className="tab" aria-selected={tab === "packs"} onClick={() => setTab("packs")}>
              Installed packs <span className="count">{packs.length}</span>
            </button>
            {inVault && (
              <button type="button" role="tab" className="tab" aria-selected={tab === "rules"} onClick={() => setTab("rules")}>
                Rule versions <span className="count">{allVersions.length}</span>
              </button>
            )}
            <button type="button" role="tab" className="tab" aria-selected={tab === "drift"} onClick={() => setTab("drift")}>
              Drift <span className="count">{drift?.length ?? 0}</span>
            </button>
          </div>

          {tab === "packs" || (tab === "rules" && !inVault) ? (
            <>
              <h2 id="packs-title" className="visually-hidden">
                Installed packs
              </h2>
              {packs.length === 0 ? (
                <p className="pane-empty">No pack is installed yet.</p>
              ) : (
                <table aria-labelledby="packs-title">
                  <thead>
                    <tr>
                      <th scope="col">Cartridge</th>
                      <th scope="col">Kind</th>
                      <th scope="col">Pack version</th>
                      <th scope="col">Module version</th>
                      <th scope="col">Covers from</th>
                      <th scope="col">Actions</th>
                    </tr>
                  </thead>
                  <tbody>
                    {packs.map((pack) => (
                      <tr
                        key={`${pack.cartridge_id}-${pack.pack_version}`}
                        className={info?.cartridge_id === pack.cartridge_id && info.pack_version === pack.pack_version ? "row-current" : undefined}
                      >
                        <th scope="row">{pack.cartridge_id}</th>
                        <td>{pack.kind}</td>
                        <td>{pack.pack_version}</td>
                        <td>{pack.module_version}</td>
                        <td>{pack.covers_from}</td>
                        <td>
                          <button type="button" onClick={() => showInfo(pack)}>
                            Details
                          </button>{" "}
                          {inVault && (
                            <button type="button" onClick={() => pin(pack)}>
                              Pin to this vault
                            </button>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </>
          ) : tab === "rules" ? (
            <>
              {inForce === undefined && allVersions.length === 0 && periods === undefined ? (
                <p className="pane-empty">
                  Look up a rule id on the right to see the version in force and every version, or show the return periods
                  of a year.
                </p>
              ) : null}
              {inForce !== undefined && (
                <>
                  <div className="pane-body">
                    <h3 id="inforce-title">
                      In force on {inForce.date} (pin set {inForce.pinSet})
                    </h3>
                  </div>
                  <table aria-labelledby="inforce-title">
                    <thead>
                      <tr>
                        <th scope="col">Rule version id</th>
                        <th scope="col">Valid from</th>
                        <th scope="col">Rate</th>
                        <th scope="col">Source</th>
                      </tr>
                    </thead>
                    <tbody>
                      {inForce.versions.map((version) => (
                        <tr key={versionId(version)}>
                          <th scope="row">{versionId(version)}</th>
                          <td>{version.valid_from}</td>
                          <td>{rateOf(version)}</td>
                          <td>{version.source}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </>
              )}
              {allVersions.length > 0 && (
                <>
                  <div className="pane-body">
                    <h3 id="versions-title">Every version of {allVersions[0].rule_id}</h3>
                  </div>
                  <table aria-labelledby="versions-title">
                    <thead>
                      <tr>
                        <th scope="col">Rule version id</th>
                        <th scope="col">Valid from</th>
                        <th scope="col">Rate</th>
                        <th scope="col">Source</th>
                      </tr>
                    </thead>
                    <tbody>
                      {allVersions.map((version) => (
                        <tr key={versionId(version)}>
                          <th scope="row">{versionId(version)}</th>
                          <td>{version.valid_from}</td>
                          <td>{rateOf(version)}</td>
                          <td>{version.source}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </>
              )}
              {periods !== undefined && (
                <>
                  <div className="pane-body">
                    <h3 id="return-periods-title">Return periods of the year of {periods.date}</h3>
                    {periods.list.some((period) => period.due_date !== null && !period.holidays_applied) && (
                      <p className="summary">
                        The pack holds no public holidays. Where a due day shown here is a public holiday, the return is due
                        on the next working day.
                      </p>
                    )}
                  </div>
                  {periods.list.length === 0 ? (
                    <p className="pane-empty">
                      The pinned pack gives no return period for that year with the vault's cartridge settings.
                    </p>
                  ) : (
                    <table aria-labelledby="return-periods-title">
                      <thead>
                        <tr>
                          <th scope="col">Code</th>
                          <th scope="col">Obligation</th>
                          <th scope="col">First day</th>
                          <th scope="col">Last day</th>
                          <th scope="col">Return due</th>
                        </tr>
                      </thead>
                      <tbody>
                        {periods.list.map((period) => (
                          <tr key={`${period.obligation}/${period.code}`}>
                            <th scope="row">{period.code}</th>
                            <td>{period.obligation}</td>
                            <td>{period.start}</td>
                            <td>{period.end}</td>
                            <td>{period.due_date ?? "No deadline in force in the pinned pack"}</td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  )}
                </>
              )}
            </>
          ) : drift === undefined ? (
            <p className="pane-empty">Choose two pin sets on the right and show the drift report.</p>
          ) : drift.length === 0 ? (
            <p className="pane-empty">No posted document would price differently.</p>
          ) : (
            <table aria-label="Drift report after a pin-set change">
              <thead>
                <tr>
                  <th scope="col">Document</th>
                  <th scope="col">Stored rule versions</th>
                  <th scope="col">Now resolves</th>
                  <th scope="col">Module stored / latest</th>
                </tr>
              </thead>
              <tbody>
                {drift.map((entry) => (
                  <tr key={entry.document_id}>
                    <th scope="row">{entry.document_id}</th>
                    <td>{entry.stored.join(", ")}</td>
                    <td>{entry.now_resolves.join(", ")}</td>
                    <td>
                      {entry.stored_module} / {entry.latest_module}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="The chosen pack and the pack forms">
          {info === undefined ? (
            <div className="pane-body">
              <h2>Pack</h2>
              <p className="pane-empty">Choose Details on a pack to see its obligations, settings and watch list.</p>
            </div>
          ) : (
            <section className="pane-body" aria-labelledby="info-title">
              <h2 id="info-title">
                {info.cartridge_id} pack version {info.pack_version}
              </h2>
              <p className="summary">
                Obligations: {info.obligations.length === 0 ? "none" : info.obligations.join(", ")}. Settings the pack
                declares: {info.configuration_keys.length === 0 ? "none" : info.configuration_keys.join(", ")}.
              </p>
              <h3 id="watch-title">Watch list: announced changes that are not law yet</h3>
              {info.watch_list.length === 0 ? (
                <p className="summary">The pack lists no announced change.</p>
              ) : (
                <table aria-labelledby="watch-title">
                  <thead>
                    <tr>
                      <th scope="col">Date</th>
                      <th scope="col">Change</th>
                      <th scope="col">Source</th>
                    </tr>
                  </thead>
                  <tbody>
                    {info.watch_list.map((entry) => (
                      <tr key={`${entry.date}-${entry.description}`}>
                        <th scope="row">{entry.date}</th>
                        <td>{entry.description}</td>
                        <td>{entry.source}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
              <p className="summary">A watch-list entry changes no computed value until a pack update makes it a rule.</p>
            </section>
          )}

          <form className="pane-foot" onSubmit={install} aria-labelledby="install-title">
            <h2 id="install-title">Install a pack</h2>
            <div className="fields">
              <label>
                Pack file, ending in .aurpack
                <input
                  id="pack-path"
                  value={path}
                  onChange={(event) => setPath(event.target.value)}
                  placeholder="/Users/you/Downloads/uk-1.aurpack"
                  autoComplete="off"
                  required
                />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Install pack
              </button>
            </div>
          </form>

          {inVault && (
            <>
              <form
                className="pane-foot"
                onSubmit={(event) => {
                  setTab("rules");
                  lookUp(event);
                }}
                aria-labelledby="lookup-title"
              >
                <h2 id="lookup-title">Rule version in force on a date</h2>
                <div className="fields">
                  <label>
                    Rule id
                    <input
                      id="rule-id"
                      value={ruleId}
                      onChange={(event) => setRuleId(event.target.value)}
                      placeholder="uk.vat.rate.standard"
                      autoComplete="off"
                      required
                    />
                  </label>
                  <label>
                    Date
                    <input id="rule-date" value={onDate} onChange={(event) => setOnDate(event.target.value)} autoComplete="off" required />
                  </label>
                </div>
                <div className="actions">
                  <button type="submit" className="primary">
                    Show the version in force
                  </button>
                </div>
              </form>

              <form
                className="pane-foot"
                onSubmit={(event) => {
                  setTab("rules");
                  showPeriods(event);
                }}
                aria-labelledby="return-periods-form-title"
              >
                <h2 id="return-periods-form-title">Return periods and due dates</h2>
                <div className="fields">
                  <label>
                    Any day of the year
                    <input
                      id="return-periods-date"
                      value={periodsDate}
                      onChange={(event) => setPeriodsDate(event.target.value)}
                      placeholder="YYYY-MM-DD"
                      autoComplete="off"
                      required
                    />
                  </label>
                </div>
                <div className="actions">
                  <button type="submit" className="primary">
                    Show the return periods
                  </button>
                </div>
              </form>

              <form className="pane-foot" onSubmit={saveSetting} aria-labelledby="setting-title">
                <h2 id="setting-title">Cartridge settings</h2>
                <p className="summary">
                  The Owner sets the values a pack declares. A key the pack does not declare, or a value of the wrong kind, is
                  refused. Choose Details on a pack to see its keys.
                </p>
                <div className="fields">
                  <label>
                    Cartridge
                    <input id="setting-cartridge" value={settingCartridge} onChange={(event) => setSettingCartridge(event.target.value)} autoComplete="off" required />
                  </label>
                  <label>
                    Key
                    <input id="setting-key" value={settingKey} onChange={(event) => setSettingKey(event.target.value)} placeholder="vat.scheme" autoComplete="off" required />
                  </label>
                  <label>
                    Value
                    <input id="setting-value" value={settingValue} onChange={(event) => setSettingValue(event.target.value)} autoComplete="off" required />
                  </label>
                </div>
                <div className="actions">
                  <button type="submit" className="primary">
                    Save setting
                  </button>
                </div>
              </form>
              <form className="pane-foot" onSubmit={exitCash} aria-labelledby="cash-exit-title">
                <h2 id="cash-exit-title">Leave the VAT cash accounting scheme</h2>
                <p className="summary">
                  Leaving the cash scheme happens on the last day of a VAT period. All VAT not yet accounted for on unpaid
                  invoices and bills goes into that period's return (HMRC VAT Notice 731, section 6), then the scheme
                  becomes standard.
                </p>
                <div className="fields">
                  <label>
                    Last day of the VAT period
                    <input value={exitDate} onChange={(event) => setExitDate(event.target.value)} placeholder="YYYY-MM-DD" autoComplete="off" required />
                  </label>
                </div>
                <div className="actions">
                  <button type="submit">Leave the cash scheme</button>
                </div>
              </form>
            </>
          )}

          <form
            className="pane-foot"
            onSubmit={(event) => {
              setTab("drift");
              showDrift(event);
            }}
            aria-labelledby="drift-title"
          >
            <h2 id="drift-title">Drift report after a pin-set change</h2>
            <div className="fields">
              <label>
                Earlier pin set
                <input id="drift-previous" value={driftPrevious} onChange={(event) => setDriftPrevious(event.target.value)} inputMode="numeric" autoComplete="off" />
              </label>
              <label>
                Newer pin set
                <input id="drift-current" value={driftCurrent} onChange={(event) => setDriftCurrent(event.target.value)} inputMode="numeric" autoComplete="off" />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Show drift report
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
