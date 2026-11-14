import { useCallback, useEffect, useState } from "react";

import { AccountsScreen } from "./AccountsScreen";
import { JournalScreen } from "./JournalScreen";
import { SelfcheckScreen } from "./SelfcheckScreen";
import { TrialBalanceScreen } from "./TrialBalanceScreen";

type Screen = "accounts" | "journal" | "trial_balance" | "selfcheck";

const SCREENS: { screen: Screen; label: string; key: string }[] = [
  { screen: "accounts", label: "Accounts", key: "1" },
  { screen: "journal", label: "Journal entry", key: "2" },
  { screen: "trial_balance", label: "Trial balance", key: "3" },
  { screen: "selfcheck", label: "Self-check", key: "4" },
];

// Alt+1 to Alt+4 by physical key: on macOS, Option+1 types a symbol, so
// the key code, not the character, names the screen.
const BY_KEY_CODE: Record<string, Screen> = {
  Digit1: "accounts",
  Digit2: "journal",
  Digit3: "trial_balance",
  Digit4: "selfcheck",
};

export function titleId(screen: Screen): string {
  return `title-${screen}`;
}

// The window: a navigation bar and the four screens. Every screen stays
// mounted, so a half-typed journal and its idempotency key survive a
// switch; the inactive ones are hidden.
export function App() {
  const [screen, setScreen] = useState<Screen>("accounts");
  const [switches, setSwitches] = useState(0);

  const show = useCallback((next: Screen) => {
    setScreen(next);
    setSwitches((count) => count + 1);
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) {
        return;
      }
      const next = BY_KEY_CODE[event.code];
      if (next !== undefined) {
        event.preventDefault();
        show(next);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [show]);

  // The heading of the screen takes focus after a switch, so that the
  // next Tab starts inside that screen.
  useEffect(() => {
    if (switches > 0) {
      document.getElementById(titleId(screen))?.focus();
    }
  }, [screen, switches]);

  return (
    <>
      <nav className="nav" aria-label="Screens">
        <ul>
          {SCREENS.map((entry) => (
            <li key={entry.screen}>
              <button
                type="button"
                aria-current={entry.screen === screen ? "page" : undefined}
                aria-keyshortcuts={`Alt+${entry.key}`}
                onClick={() => show(entry.screen)}
              >
                {entry.label} <kbd>Alt+{entry.key}</kbd>
              </button>
            </li>
          ))}
        </ul>
      </nav>
      <AccountsScreen active={screen === "accounts"} titleId={titleId("accounts")} />
      <JournalScreen active={screen === "journal"} titleId={titleId("journal")} />
      <TrialBalanceScreen active={screen === "trial_balance"} titleId={titleId("trial_balance")} />
      <SelfcheckScreen active={screen === "selfcheck"} titleId={titleId("selfcheck")} />
    </>
  );
}

export type ScreenProps = { active: boolean; titleId: string };
