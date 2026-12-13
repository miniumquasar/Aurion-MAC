import { useEffect, useState } from "react";
import type { ReactNode } from "react";

import type { Screen } from "../App";
import { send } from "../channel";
import type { LicenceView } from "../generated/LicenceView";
import type { SessionView } from "../generated/SessionView";
import { CommandBar } from "./CommandBar";
import { Icon } from "./Icon";
import type { Glyph } from "./Icon";
import { entryOf, isBuilt } from "./nav";
import type { Module, Place, Stage } from "./nav";
import { COMMAND_KEY, OPTION_KEY, PALETTES, choosePalette, nextDensity, nextTheme, toggleModules, usePreferences } from "./platform";

// The chrome of the window: the stage rail, the module panel, the top bar
// with the command bar, and the context bar that states the scope of every
// figure below it. The chrome reads the kernel and decides nothing.

type ShellProps = {
  stages: Stage[];
  place: Place | undefined;
  screen: Screen;
  // False while the page of a module with no engine is shown.
  onScreenPage: boolean;
  session: SessionView | undefined;
  vaultPath: string;
  // Changes on every move, so the context bar reads the kernel again.
  moves: number;
  onScreen: (screen: Screen) => void;
  onModule: (stageId: string, moduleId: string) => void;
  children: ReactNode;
};

type Context = { lockDate: string | undefined; airGap: boolean | undefined; licence: LicenceView | undefined };

const ROLE_WORDS: Record<SessionView["role"], string> = {
  owner: "Owner",
  reviewer: "Reviewer",
  preparer: "Preparer",
  viewer: "Viewer",
};

const THEME_ICON: Record<"system" | "light" | "dark", Glyph> = { system: "auto", light: "sun", dark: "moon" };
const THEME_WORDS = { system: "Theme follows the system", light: "Light theme", dark: "Dark theme" };
const DENSITY_WORDS = { comfortable: "Comfortable rows", compact: "Compact rows", dense: "Dense rows" };

// The licence line of the title bar (H2): the holder, or why the books are read-only.
function licenceWords(view: LicenceView | undefined): string | undefined {
  if (view === undefined) {
    return undefined;
  }
  if (view.state === "read_only") {
    return "Licence ended: read-only";
  }
  if (view.state === "unlicensed") {
    return "Unlicensed";
  }
  return view.holder === null ? undefined : `Licensed to ${view.holder}`;
}

// The last part of the vault's path, without its extension: the name a
// person gave the client's file.
function vaultName(path: string): string {
  const parts = path.split(/[\\/]/).filter((part) => part !== "");
  const last = parts[parts.length - 1] ?? "";
  return last.replace(/\.[A-Za-z0-9]+$/, "");
}

export function Shell(props: ShellProps) {
  const { stages, place, screen, onScreenPage, session, vaultPath, moves, onScreen, onModule, children } = props;
  const preferences = usePreferences();
  const [palette, setPalette] = useState(false);
  const [context, setContext] = useState<Context>({ lockDate: undefined, airGap: undefined, licence: undefined });
  const sessionId = session?.session_id;

  // Cmd or Ctrl with K opens the command bar from anywhere.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && !event.altKey && event.code === "KeyK") {
        event.preventDefault();
        setPalette((open) => !open);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  // The scope the context bar states, read from the kernel after each move.
  useEffect(() => {
    let current = true;
    const load = async () => {
      const airGap = await send({ command: "air_gap_state", args: {} }, "air_gap");
      const licence = await send({ command: "licence_status", args: {} }, "licence");
      const years =
        sessionId === undefined ? undefined : await send({ command: "list_fiscal_years", args: {} }, "fiscal_year_list");
      if (current) {
        setContext({
          airGap: airGap.ok ? airGap.value.on : undefined,
          lockDate: years !== undefined && years.ok ? years.value.lock_date : undefined,
          licence: licence.ok ? licence.value : undefined,
        });
      }
    };
    void load();
    return () => {
      current = false;
    };
  }, [sessionId, moves, screen]);

  const openStage = (stage: Stage) => {
    const module = entryOf(stage);
    if (module !== undefined) {
      openModule(stage, module);
    }
  };

  const openModule = (stage: Stage, module: Module) => {
    const first = module.views[0];
    if (first !== undefined) {
      onScreen(first.screen);
    } else {
      onModule(stage.id, module.id);
    }
  };

  const name = vaultName(vaultPath);
  const stage = place?.stage;
  const module = place?.module;
  const showModules = preferences.modules && stage !== undefined;

  return (
    <div className={showModules ? "app" : "app app-no-modules"}>
      <header className="topbar" data-tauri-drag-region>
        <button type="button" className="switcher" onClick={() => onScreen("library")} title="Client library">
          <span className="switcher-badge" aria-hidden="true">
            {session === undefined ? "–" : name.slice(0, 2).toUpperCase()}
          </span>
          <span className="switcher-name">{session === undefined ? "No client open" : name}</span>
          <Icon name="chevron" size="14" />
        </button>
        {licenceWords(context.licence) !== undefined && <span className="topbar-licence">{licenceWords(context.licence)}</span>}
        <span className="topbar-space" data-tauri-drag-region />
        <button type="button" className="search" onClick={() => setPalette(true)} aria-keyshortcuts="Meta+K Control+K">
          <Icon name="search" />
          <span className="search-words">Find a screen, a list or a report</span>
          <kbd className="keycap">{COMMAND_KEY === "Ctrl" ? "Ctrl K" : `${COMMAND_KEY}K`}</kbd>
        </button>
        <span className="topbar-space" data-tauri-drag-region />
        <button
          type="button"
          className="icon-button"
          onClick={toggleModules}
          aria-pressed={preferences.modules}
          title={preferences.modules ? "Hide the module panel" : "Show the module panel"}
        >
          <Icon name="panel" />
          <span className="visually-hidden">Module panel</span>
        </button>
        <button type="button" className="icon-button" onClick={nextDensity} title={`${DENSITY_WORDS[preferences.density]}. Press to change`}>
          <Icon name="rows" />
          <span className="visually-hidden">{DENSITY_WORDS[preferences.density]}</span>
        </button>
        <select
          className="palette-select"
          aria-label="Palette"
          title="Palette"
          value={preferences.palette}
          onChange={(event) => choosePalette(event.target.value)}
        >
          {PALETTES.map(([id, name]) => (
            <option key={id} value={id}>
              {name}
            </option>
          ))}
        </select>
        <button type="button" className="icon-button" onClick={nextTheme} title={`${THEME_WORDS[preferences.theme]}. Press to change`}>
          <Icon name={THEME_ICON[preferences.theme]} />
          <span className="visually-hidden">{THEME_WORDS[preferences.theme]}</span>
        </button>
        {session === undefined ? null : (
          <span className="avatar" title={`Signed in as ${ROLE_WORDS[session.role]}`}>
            <Icon name="person" size="14" />
          </span>
        )}
      </header>

      <nav className="rail" aria-label="Stages">
        <span className="rail-logo" aria-hidden="true">
          <span className="rail-logo-tile">
            <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
              <path d="M3 13 8 3l5 10" />
              <path d="M5.5 9.5h5" />
            </svg>
          </span>
        </span>
        <ul className="rail-list">
          {stages.map((entry) => (
            <li key={entry.id} className={entry.number === "1" || entry.id === "control" ? "rail-item rail-item-divided" : "rail-item"}>
              <button
                type="button"
                className="rail-button"
                aria-current={entry.id === stage?.id ? "true" : undefined}
                title={entry.summary}
                onClick={() => openStage(entry)}
              >
                {entry.number === undefined ? null : <span className="rail-number">{entry.number}</span>}
                <Icon name={entry.icon} size="18" />
                <span className="rail-label">{entry.label}</span>
              </button>
            </li>
          ))}
        </ul>
      </nav>

      {showModules ? (
        <nav className="modules" aria-label={`${stage.label} modules`}>
          <div className="modules-head">
            <span className="eyebrow">{stage.number === undefined ? "Workspace" : `Stage ${stage.number}`}</span>
            <span className="modules-title">{stage.label}</span>
          </div>
          <p className="modules-summary">{stage.summary}</p>
          <ul className="modules-list">
            {stage.modules.map((entry) => (
              <li key={entry.id}>
                <button
                  type="button"
                  className={isBuilt(entry) ? "module" : "module module-unbuilt"}
                  aria-current={entry.id === module?.id ? "page" : undefined}
                  onClick={() => openModule(stage, entry)}
                >
                  <span className="module-label">{entry.label}</span>
                  {isBuilt(entry) ? null : <span className="module-soon">Not built</span>}
                </button>
              </li>
            ))}
          </ul>
        </nav>
      ) : null}

      <div className="contextbar" role="group" aria-label="Scope of the figures on this page">
        {session === undefined ? (
          <span className="context-chip">
            <span className="context-label">Client</span>
            <span className="context-value">None open</span>
          </span>
        ) : (
          <>
            <span className="context-chip">
              <span className="context-label">Client</span>
              <span className="context-value">{name}</span>
            </span>
            <span className="context-chip">
              <span className="context-label">Book</span>
              <span className="context-value">One book {"·"} United Kingdom</span>
            </span>
            <span className={context.lockDate === undefined ? "context-chip" : "context-chip context-chip-caution"}>
              <Icon name="lock" size="14" />
              <span className="context-label">Locked to</span>
              <span className="context-value">{context.lockDate ?? "No lock date"}</span>
            </span>
            <span className="context-chip">
              <span className="context-label">Role</span>
              <span className="context-value">{ROLE_WORDS[session.role]}</span>
            </span>
          </>
        )}
        <span className="context-space" />
        {context.airGap === undefined ? null : (
          <span className={context.airGap ? "context-note context-note-positive" : "context-note context-note-caution"}>
            <Icon name="shield" size="14" />
            {context.airGap ? "Air-gap on: nothing leaves this computer" : "Air-gap off"}
          </span>
        )}
      </div>

      <div className="workspace">
        {context.licence?.holder ? <p className="print-holder">Licensed to {context.licence.holder}</p> : null}
        {onScreenPage && module !== undefined && module.views.length > 1 ? (
          <div className="views" role="navigation" aria-label={`${module.label} views`}>
            {module.views.map((view) => (
              <button
                key={view.screen}
                type="button"
                className="view"
                aria-current={view.screen === screen ? "page" : undefined}
                aria-keyshortcuts={view.key === undefined ? undefined : `Alt+${view.key}`}
                onClick={() => onScreen(view.screen)}
              >
                {view.label}
                {view.key === undefined ? null : (
                  <kbd className="keycap">
                    {OPTION_KEY}
                    {view.key}
                  </kbd>
                )}
              </button>
            ))}
          </div>
        ) : null}
        {children}
      </div>

      {palette ? <CommandBar stages={stages} onScreen={onScreen} onModule={onModule} onClose={() => setPalette(false)} /> : null}
    </div>
  );
}
