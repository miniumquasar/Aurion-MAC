import { useEffect, useMemo, useRef, useState } from "react";

import type { Screen } from "../App";
import { Icon } from "./Icon";
import { isBuilt } from "./nav";
import type { Stage } from "./nav";
import { OPTION_KEY } from "./platform";

// The command bar in Find mode: every place in the window, by name. Ask and
// Do are shown and switched off: there is no engine that answers questions
// about the books or drafts work from a sentence, and the bar says so rather
// than pretend.

type Destination =
  | { kind: "screen"; id: string; label: string; where: string; screen: Screen; key?: string }
  | { kind: "module"; id: string; label: string; where: string; stageId: string; moduleId: string };

type CommandBarProps = {
  stages: Stage[];
  onScreen: (screen: Screen) => void;
  onModule: (stageId: string, moduleId: string) => void;
  onClose: () => void;
};

function destinations(stages: Stage[]): Destination[] {
  const list: Destination[] = [];
  for (const stage of stages) {
    for (const module of stage.modules) {
      if (!isBuilt(module)) {
        list.push({
          kind: "module",
          id: `module-${stage.id}-${module.id}`,
          label: module.label,
          where: `${stage.label} · not built yet`,
          stageId: stage.id,
          moduleId: module.id,
        });
      }
      for (const view of module.views) {
        const entry: Destination = {
          kind: "screen",
          id: `screen-${stage.id}-${module.id}-${view.screen}`,
          label: view.label,
          where: `${stage.label} · ${module.label}`,
          screen: view.screen,
        };
        list.push(view.key === undefined ? entry : { ...entry, key: view.key });
      }
    }
  }
  return list;
}

export function CommandBar({ stages, onScreen, onModule, onClose }: CommandBarProps) {
  const [query, setQuery] = useState("");
  const [current, setCurrent] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const all = useMemo(() => destinations(stages), [stages]);

  const words = query.trim().toLowerCase().split(/\s+/).filter((word) => word !== "");
  const found = all.filter((entry) => {
    const text = `${entry.label} ${entry.where}`.toLowerCase();
    return words.every((word) => text.includes(word));
  });

  useEffect(() => {
    input.current?.focus();
  }, []);

  const go = (entry: Destination | undefined) => {
    if (entry === undefined) {
      return;
    }
    if (entry.kind === "screen") {
      onScreen(entry.screen);
    } else {
      onModule(entry.stageId, entry.moduleId);
    }
    onClose();
  };

  const onKeyDown = (event: React.KeyboardEvent) => {
    if (event.key === "Escape") {
      event.preventDefault();
      onClose();
    } else if (event.key === "ArrowDown") {
      event.preventDefault();
      setCurrent((index) => (index + 1 < found.length ? index + 1 : 0));
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      setCurrent((index) => (index > 0 ? index - 1 : found.length > 0 ? found.length - 1 : 0));
    } else if (event.key === "Enter") {
      event.preventDefault();
      go(found[current]);
    }
  };

  const active = found[current];

  return (
    <div className="scrim" onMouseDown={onClose}>
      <div
        className="palette"
        role="dialog"
        aria-modal="true"
        aria-label="Command bar"
        onMouseDown={(event) => event.stopPropagation()}
        onKeyDown={onKeyDown}
      >
        <div className="palette-head">
          <Icon name="search" />
          <input
            ref={input}
            className="palette-input"
            type="text"
            role="combobox"
            aria-expanded="true"
            aria-controls="palette-results"
            aria-activedescendant={active?.id}
            aria-label="Find a place in the window"
            placeholder="Find a screen, a list or a report"
            value={query}
            onChange={(event) => {
              setQuery(event.target.value);
              setCurrent(0);
            }}
          />
          <div className="segmented" role="group" aria-label="Command bar mode">
            <button type="button" className="segment" aria-pressed="true">
              Find
            </button>
            <button type="button" className="segment" disabled title="Not built yet: no engine answers questions about the books">
              Ask
            </button>
            <button type="button" className="segment" disabled title="Not built yet: work is prepared from confirmed treatments, not from a sentence">
              Do
            </button>
          </div>
        </div>
        <ul id="palette-results" className="palette-results" role="listbox" aria-label="Places">
          {found.map((entry, index) => (
            <li
              key={entry.id}
              id={entry.id}
              role="option"
              aria-selected={index === current}
              className={index === current ? "palette-row palette-row-current" : "palette-row"}
              onMouseEnter={() => setCurrent(index)}
              onClick={() => go(entry)}
            >
              <span className="palette-label">{entry.label}</span>
              <span className="palette-where">{entry.where}</span>
              {entry.kind === "screen" && entry.key !== undefined ? (
                <kbd className="keycap">
                  {OPTION_KEY}
                  {entry.key}
                </kbd>
              ) : null}
            </li>
          ))}
        </ul>
        {found.length === 0 ? <p className="palette-empty">Nothing in the window has that name.</p> : null}
        <p className="palette-foot">
          <kbd className="keycap">{"↑"}</kbd>
          <kbd className="keycap">{"↓"}</kbd> to move <kbd className="keycap">Enter</kbd> to open{" "}
          <kbd className="keycap">Esc</kbd> to close
        </p>
      </div>
    </div>
  );
}
