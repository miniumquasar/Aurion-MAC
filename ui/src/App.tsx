import { useCallback, useEffect, useState } from "react";

import { AccountsScreen } from "./AccountsScreen";
import type { DrillTargetRecord } from "./generated/DrillTargetRecord";
import { JournalScreen } from "./JournalScreen";
import { PostingListScreen } from "./PostingListScreen";
import { SelfcheckScreen } from "./SelfcheckScreen";
import { StatementScreen } from "./StatementScreen";
import { TrialBalanceScreen } from "./TrialBalanceScreen";

export type Screen =
  | "accounts"
  | "journal"
  | "trial_balance"
  | "profit_and_loss"
  | "balance_sheet"
  | "selfcheck"
  | "postings";

// What a report cell asks the Posting list to open, and where Esc returns:
// the screen it came from and the element that had focus there.
export type DrillRequest = {
  target: DrillTargetRecord;
  title: string;
  back: Screen;
  backFocusId: string;
};

export type DrillProps = { onDrill: (request: DrillRequest) => void };

// The Posting list is reached by opening a cell, so it has no entry here.
const SCREENS: { screen: Exclude<Screen, "postings">; label: string; key: string }[] = [
  { screen: "accounts", label: "Accounts", key: "1" },
  { screen: "journal", label: "Journal entry", key: "2" },
  { screen: "trial_balance", label: "Trial balance", key: "3" },
  { screen: "profit_and_loss", label: "Profit and loss", key: "5" },
  { screen: "balance_sheet", label: "Balance sheet", key: "6" },
  { screen: "selfcheck", label: "Self-check", key: "4" },
];

// Alt+1 to Alt+6 by physical key: on macOS, Option+1 types a symbol, so
// the key code, not the character, names the screen.
const BY_KEY_CODE: Record<string, Screen> = {
  Digit1: "accounts",
  Digit2: "journal",
  Digit3: "trial_balance",
  Digit4: "selfcheck",
  Digit5: "profit_and_loss",
  Digit6: "balance_sheet",
};

export function titleId(screen: Screen): string {
  return `title-${screen}`;
}

// The window: a navigation bar and the screens. Every screen stays
// mounted, so a half-typed journal and its idempotency key survive a
// switch; the inactive ones are hidden.
export function App() {
  const [screen, setScreen] = useState<Screen>("accounts");
  const [switches, setSwitches] = useState(0);
  const [drill, setDrill] = useState<DrillRequest | undefined>(undefined);
  // The element that takes focus after the next switch, set when the
  // Posting list hands the person back to the cell they opened.
  const [refocus, setRefocus] = useState<string | undefined>(undefined);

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

  const openDrill = useCallback(
    (request: DrillRequest) => {
      setDrill(request);
      show("postings");
    },
    [show],
  );

  const closeDrill = useCallback(() => {
    if (drill !== undefined) {
      setRefocus(drill.backFocusId);
      show(drill.back);
    }
  }, [drill, show]);

  // Runs after the heading effect, so the cell wins the focus.
  useEffect(() => {
    if (refocus !== undefined) {
      document.getElementById(refocus)?.focus();
      setRefocus(undefined);
    }
  }, [refocus, screen]);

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
      <TrialBalanceScreen active={screen === "trial_balance"} titleId={titleId("trial_balance")} onDrill={openDrill} />
      <StatementScreen
        kind="profit_and_loss"
        active={screen === "profit_and_loss"}
        titleId={titleId("profit_and_loss")}
        onDrill={openDrill}
      />
      <StatementScreen
        kind="balance_sheet"
        active={screen === "balance_sheet"}
        titleId={titleId("balance_sheet")}
        onDrill={openDrill}
      />
      <PostingListScreen active={screen === "postings"} titleId={titleId("postings")} drill={drill} onBack={closeDrill} />
      <SelfcheckScreen active={screen === "selfcheck"} titleId={titleId("selfcheck")} />
    </>
  );
}

export type ScreenProps = { active: boolean; titleId: string };
