import { useSyncExternalStore } from "react";

// What the window is drawn for. One bundle serves both shells: the page
// carries `data-platform`, and platform/mac.css and platform/windows.css
// style only their own. None of this is accounting state; the preferences
// are how one person likes this computer's window to look.

export type Platform = "mac" | "windows";
export type Theme = "system" | "light" | "dark";
export type Density = "comfortable" | "compact" | "dense";

// H1: AURION's own teal, then the eight suite palettes (styles.css, from Aeterna's palettes.json).
export const PALETTES: [string, string][] = [
  ["aurion", "AURION teal"],
  ["burgundy", "Burgundy & Slate"],
  ["sapphire", "Sapphire"],
  ["emerald", "Emerald & Gold"],
  ["graphite", "Graphite & Copper"],
  ["indigo", "Indigo"],
  ["onyx", "Onyx & Champagne"],
  ["aubergine", "Aubergine & Rose Gold"],
  ["petrol", "Petrol & Pearl"],
];

export function detectPlatform(): Platform {
  return /Mac|iPhone|iPad/.test(navigator.userAgent) ? "mac" : "windows";
}

export const PLATFORM: Platform = detectPlatform();

// The modifier of the command keys, as that platform writes it.
export const COMMAND_KEY = PLATFORM === "mac" ? "⌘" : "Ctrl";
export const OPTION_KEY = PLATFORM === "mac" ? "⌥" : "Alt+";

type Preferences = { theme: Theme; density: Density; modules: boolean; palette: string };

const STORE_KEY = "aurion.window";
const THEMES: Theme[] = ["system", "light", "dark"];
const DENSITIES: Density[] = ["compact", "comfortable", "dense"];

function read(): Preferences {
  const fallback: Preferences = { theme: "system", density: "compact", modules: true, palette: "aurion" };
  try {
    const raw = window.localStorage.getItem(STORE_KEY);
    if (raw === null) {
      return fallback;
    }
    const parsed: unknown = JSON.parse(raw);
    if (typeof parsed !== "object" || parsed === null) {
      return fallback;
    }
    const theme = "theme" in parsed ? THEMES.find((candidate) => candidate === parsed.theme) : undefined;
    const density = "density" in parsed ? DENSITIES.find((candidate) => candidate === parsed.density) : undefined;
    const modules = "modules" in parsed && typeof parsed.modules === "boolean" ? parsed.modules : fallback.modules;
    const palette = "palette" in parsed ? PALETTES.find(([id]) => id === parsed.palette)?.[0] : undefined;
    return { theme: theme ?? fallback.theme, density: density ?? fallback.density, modules, palette: palette ?? fallback.palette };
  } catch {
    // Storage that cannot be read gives the defaults.
    return fallback;
  }
}

let preferences: Preferences = read();
const listeners = new Set<() => void>();

function apply() {
  const root = document.documentElement;
  root.dataset.platform = PLATFORM;
  root.dataset.density = preferences.density;
  if (preferences.palette === "aurion") {
    delete root.dataset.palette;
  } else {
    root.dataset.palette = preferences.palette;
  }
  if (preferences.theme === "system") {
    delete root.dataset.theme;
  } else {
    root.dataset.theme = preferences.theme;
  }
}

function change(next: Partial<Preferences>) {
  preferences = { ...preferences, ...next };
  try {
    window.localStorage.setItem(STORE_KEY, JSON.stringify(preferences));
  } catch {
    // The choice still holds for this window.
  }
  apply();
  listeners.forEach((listener) => listener());
}

// Called once before the first render, so the page never flashes the other
// theme. A window that is not the front one dims its chrome, as the platform's
// own windows do.
export function startPlatform() {
  apply();
  const root = document.documentElement;
  window.addEventListener("blur", () => {
    root.dataset.window = "inactive";
  });
  window.addEventListener("focus", () => {
    delete root.dataset.window;
  });
}

function after<T>(list: T[], current: T): T {
  const index = list.indexOf(current);
  return list[index + 1] ?? list[0] ?? current;
}

export function nextTheme() {
  change({ theme: after(THEMES, preferences.theme) });
}

export function nextDensity() {
  change({ density: after(DENSITIES, preferences.density) });
}

export function choosePalette(palette: string) {
  if (PALETTES.some(([id]) => id === palette)) {
    change({ palette });
  }
}

export function toggleModules() {
  change({ modules: !preferences.modules });
}

export function usePreferences(): Preferences {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => preferences,
  );
}
