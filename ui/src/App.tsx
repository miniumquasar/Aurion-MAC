import { Fragment, useCallback, useEffect, useState } from "react";

import { AccountsScreen } from "./AccountsScreen";
import { AgedListScreen } from "./AgedListScreen";
import { AttachmentsScreen } from "./AttachmentsScreen";
import { BankDocumentScreen } from "./BankDocumentScreen";
import { BankImportScreen } from "./BankImportScreen";
import { BankTransferScreen } from "./BankTransferScreen";
import { BatchCodingScreen } from "./BatchCodingScreen";
import { CloseScreen } from "./CloseScreen";
import { ContactsScreen } from "./ContactsScreen";
import { CreateVaultScreen } from "./CreateVaultScreen";
import type { DrillTargetRecord } from "./generated/DrillTargetRecord";
import { JournalScreen } from "./JournalScreen";
import { LibraryScreen } from "./LibraryScreen";
import { OpenVaultScreen } from "./OpenVaultScreen";
import { OpeningBalanceScreen } from "./OpeningBalanceScreen";
import { PacksScreen } from "./PacksScreen";
import { PayablesScreen } from "./PayablesScreen";
import { PeriodsScreen } from "./PeriodsScreen";
import { PostingListScreen } from "./PostingListScreen";
import { ProposalsScreen } from "./ProposalsScreen";
import { ChartsScreen } from "./ChartsScreen";
import { RatiosScreen } from "./RatiosScreen";
import { ReconcileScreen } from "./ReconcileScreen";
import { ReceiptScreen } from "./ReceiptScreen";
import { ReceivablesScreen } from "./ReceivablesScreen";
import { SalesInvoiceScreen } from "./SalesInvoiceScreen";
import { SelfcheckScreen } from "./SelfcheckScreen";
import { SlicesScreen } from "./SlicesScreen";
import { ReturnScreen } from "./ReturnScreen";
import { StatutoryScreen } from "./StatutoryScreen";
import { useAppState } from "./session";
import { StatementScreen } from "./StatementScreen";
import { SupplierBillScreen } from "./SupplierBillScreen";
import { TaxCodesScreen } from "./TaxCodesScreen";
import { TrackingScreen } from "./TrackingScreen";
import { TrialBalanceScreen } from "./TrialBalanceScreen";
import { UsersScreen } from "./UsersScreen";
import { VaultScreen } from "./VaultScreen";
import { YearEndScreen } from "./YearEndScreen";

export type Screen =
  | "accounts"
  | "journal"
  | "contacts"
  | "tax_codes"
  | "sales_invoice"
  | "supplier_bill"
  | "payables"
  | "receipts"
  | "receivables"
  | "aged_receivables"
  | "aged_payables"
  | "bank_document"
  | "bank_transfer"
  | "bank_import"
  | "batch_coding"
  | "reconcile"
  | "opening_balances"
  | "tracking"
  | "attachments"
  | "trial_balance"
  | "profit_and_loss"
  | "balance_sheet"
  | "periods"
  | "statutory"
  | "return"
  | "slices"
  | "year_end"
  | "close"
  | "proposals"
  | "ratios"
  | "charts"
  | "users"
  | "selfcheck"
  | "postings"
  | "create_vault"
  | "open_vault"
  | "packs"
  | "library"
  | "vault";

// What a report cell asks the Posting list to open, and where Esc returns:
// the screen it came from and the element that had focus there.
export type DrillRequest = {
  target: DrillTargetRecord;
  title: string;
  back: Screen;
  backFocusId: string;
};

export type DrillProps = { onDrill: (request: DrillRequest) => void };

type Entry = { screen: Exclude<Screen, "postings">; label: string; key: string };

// The Posting list is reached by opening a cell, so it has no entry here.
// The ledger screens exist only while a vault is open; the vault screens
// are what a window with no vault offers.
const LEDGER_SCREENS: Entry[] = [
  { screen: "accounts", label: "Accounts", key: "1" },
  { screen: "journal", label: "Journal entry", key: "2" },
  { screen: "contacts", label: "Contacts", key: "C" },
  { screen: "tax_codes", label: "Tax codes", key: "T" },
  { screen: "sales_invoice", label: "Sales invoice", key: "I" },
  { screen: "supplier_bill", label: "Supplier bill", key: "B" },
  { screen: "payables", label: "Payables", key: "P" },
  { screen: "receipts", label: "Receipt and payment", key: "R" },
  { screen: "receivables", label: "Receivables", key: "V" },
  { screen: "aged_receivables", label: "Aged receivables", key: "A" },
  { screen: "aged_payables", label: "Aged payables", key: "D" },
  { screen: "bank_document", label: "Bank spend and receive", key: "K" },
  { screen: "bank_transfer", label: "Bank transfer", key: "F" },
  { screen: "bank_import", label: "Bank import", key: "M" },
  { screen: "batch_coding", label: "Batch coding", key: "Q" },
  { screen: "reconcile", label: "Reconcile", key: "E" },
  { screen: "opening_balances", label: "Opening balances", key: "O" },
  { screen: "tracking", label: "Tracking", key: "X" },
  { screen: "attachments", label: "Attachments", key: "Z" },
  { screen: "trial_balance", label: "Trial balance", key: "3" },
  { screen: "profit_and_loss", label: "Profit and loss", key: "5" },
  { screen: "balance_sheet", label: "Balance sheet", key: "6" },
  { screen: "periods", label: "Periods and lock", key: "L" },
  { screen: "statutory", label: "Statutory periods", key: "S" },
  { screen: "return", label: "VAT return draft", key: "H" },
  { screen: "slices", label: "Management slices", key: "G" },
  { screen: "year_end", label: "Year-end close", key: "Y" },
  { screen: "close", label: "Close", key: "W" },
  { screen: "proposals", label: "Proposals", key: "0" },
  { screen: "ratios", label: "Ratios", key: "-" },
  { screen: "charts", label: "Charts", key: "=" },
  { screen: "users", label: "Users", key: "U" },
];
const START_SCREENS: Entry[] = [
  { screen: "create_vault", label: "Create vault", key: "7" },
  { screen: "open_vault", label: "Open vault", key: "8" },
];
const COMMON_SCREENS: Entry[] = [
  { screen: "library", label: "Library", key: "J" },
  { screen: "packs", label: "Packs and rates", key: "N" },
  { screen: "vault", label: "Backup and restore", key: "9" },
  { screen: "selfcheck", label: "Self-check", key: "4" },
];
const PRE_SESSION: Screen[] = ["create_vault", "open_vault"];
const NEEDS_SESSION: Screen[] = ["accounts", "journal", "contacts", "tax_codes", "sales_invoice", "supplier_bill", "payables", "receipts", "receivables", "aged_receivables", "aged_payables", "bank_document", "bank_transfer", "bank_import", "batch_coding", "reconcile", "opening_balances", "tracking", "attachments", "trial_balance", "profit_and_loss", "balance_sheet", "periods", "statutory", "return", "slices", "year_end", "close", "proposals", "ratios", "charts", "users", "postings"];

// Alt+1 to Alt+9, Alt+C, Alt+T, Alt+I, Alt+B, Alt+P, Alt+R, Alt+V, Alt+A, Alt+D, Alt+K, Alt+F, Alt+M, Alt+Q, Alt+E, Alt+O, Alt+X, Alt+Z, Alt+L, Alt+S, Alt+G, Alt+H, Alt+Y, Alt+W, Alt+0, Alt+U, Alt+J and Alt+N by physical key: on macOS, Option+1 types a symbol, so
// the key code, not the character, names the screen.
const BY_KEY_CODE: Record<string, Screen> = {
  Digit1: "accounts",
  Digit2: "journal",
  Digit3: "trial_balance",
  Digit4: "selfcheck",
  Digit5: "profit_and_loss",
  Digit6: "balance_sheet",
  Digit7: "create_vault",
  Digit8: "open_vault",
  Digit9: "vault",
  KeyC: "contacts",
  KeyT: "tax_codes",
  KeyI: "sales_invoice",
  KeyB: "supplier_bill",
  KeyP: "payables",
  KeyR: "receipts",
  KeyV: "receivables",
  KeyA: "aged_receivables",
  KeyD: "aged_payables",
  KeyK: "bank_document",
  KeyF: "bank_transfer",
  KeyM: "bank_import",
  KeyQ: "batch_coding",
  KeyE: "reconcile",
  KeyO: "opening_balances",
  KeyX: "tracking",
  KeyZ: "attachments",
  KeyJ: "library",
  KeyL: "periods",
  KeyS: "statutory",
  KeyH: "return",
  KeyG: "slices",
  KeyY: "year_end",
  KeyW: "close",
  Digit0: "proposals",
  Minus: "ratios",
  Equal: "charts",
  KeyU: "users",
  KeyN: "packs",
};

export function titleId(screen: Screen): string {
  return `title-${screen}`;
}

// The window: a navigation bar and the screens. Every screen stays
// mounted, so a half-typed journal and its idempotency key survive a
// switch; the inactive ones are hidden.
export function App() {
  const { session } = useAppState();
  const sessionId = session?.session_id;
  const [screen, setScreen] = useState<Screen>("open_vault");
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
      if (next !== undefined && offered(next, sessionId !== undefined)) {
        event.preventDefault();
        show(next);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [show, sessionId]);

  // The window follows the vault: entering one leaves the start screens, and
  // losing it leaves the ledger screens. What was drilled belongs to the
  // vault that was open.
  useEffect(() => {
    setDrill(undefined);
    if (sessionId !== undefined && PRE_SESSION.includes(screen)) {
      show("accounts");
    } else if (sessionId === undefined && NEEDS_SESSION.includes(screen)) {
      show("open_vault");
    }
    // Only a change of session moves the window.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sessionId]);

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

  const entries = [...(sessionId === undefined ? START_SCREENS : LEDGER_SCREENS), ...COMMON_SCREENS];
  return (
    <>
      <nav className="nav" aria-label="Screens">
        <ul>
          {entries.map((entry) => (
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
      {sessionId === undefined ? (
        <>
          <CreateVaultScreen active={screen === "create_vault"} titleId={titleId("create_vault")} />
          <OpenVaultScreen active={screen === "open_vault"} titleId={titleId("open_vault")} />
        </>
      ) : (
        // A new session remounts every ledger screen: none keeps what it
        // read from another vault.
        <Fragment key={sessionId}>
          <AccountsScreen active={screen === "accounts"} titleId={titleId("accounts")} />
          <JournalScreen active={screen === "journal"} titleId={titleId("journal")} />
          <ContactsScreen active={screen === "contacts"} titleId={titleId("contacts")} />
          <TaxCodesScreen active={screen === "tax_codes"} titleId={titleId("tax_codes")} />
          <SalesInvoiceScreen active={screen === "sales_invoice"} titleId={titleId("sales_invoice")} />
          <SupplierBillScreen active={screen === "supplier_bill"} titleId={titleId("supplier_bill")} />
          <PayablesScreen active={screen === "payables"} titleId={titleId("payables")} />
          <ReceiptScreen active={screen === "receipts"} titleId={titleId("receipts")} />
          <ReceivablesScreen active={screen === "receivables"} titleId={titleId("receivables")} />
          <AgedListScreen
            side="receivable"
            screen="aged_receivables"
            active={screen === "aged_receivables"}
            titleId={titleId("aged_receivables")}
            onDrill={openDrill}
          />
          <AgedListScreen
            side="payable"
            screen="aged_payables"
            active={screen === "aged_payables"}
            titleId={titleId("aged_payables")}
            onDrill={openDrill}
          />
          <BankDocumentScreen active={screen === "bank_document"} titleId={titleId("bank_document")} />
          <BankTransferScreen active={screen === "bank_transfer"} titleId={titleId("bank_transfer")} />
          <BankImportScreen active={screen === "bank_import"} titleId={titleId("bank_import")} />
          <BatchCodingScreen active={screen === "batch_coding"} titleId={titleId("batch_coding")} />
          <ReconcileScreen active={screen === "reconcile"} titleId={titleId("reconcile")} />
          <OpeningBalanceScreen active={screen === "opening_balances"} titleId={titleId("opening_balances")} />
          <TrackingScreen active={screen === "tracking"} titleId={titleId("tracking")} />
          <AttachmentsScreen active={screen === "attachments"} titleId={titleId("attachments")} />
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
          <PeriodsScreen active={screen === "periods"} titleId={titleId("periods")} />
          <StatutoryScreen active={screen === "statutory"} titleId={titleId("statutory")} />
          <ReturnScreen active={screen === "return"} titleId={titleId("return")} />
          <SlicesScreen active={screen === "slices"} titleId={titleId("slices")} />
          <YearEndScreen active={screen === "year_end"} titleId={titleId("year_end")} />
          <CloseScreen active={screen === "close"} titleId={titleId("close")} />
          <ProposalsScreen active={screen === "proposals"} titleId={titleId("proposals")} />
          <RatiosScreen active={screen === "ratios"} titleId={titleId("ratios")} />
          <ChartsScreen active={screen === "charts"} titleId={titleId("charts")} />
          <UsersScreen active={screen === "users"} titleId={titleId("users")} />
          <PostingListScreen active={screen === "postings"} titleId={titleId("postings")} drill={drill} onBack={closeDrill} />
        </Fragment>
      )}
      <PacksScreen key={sessionId ?? "no-vault"} active={screen === "packs"} titleId={titleId("packs")} />
      <LibraryScreen active={screen === "library"} titleId={titleId("library")} onNavigate={show} />
      <VaultScreen active={screen === "vault"} titleId={titleId("vault")} onNavigate={show} />
      <SelfcheckScreen active={screen === "selfcheck"} titleId={titleId("selfcheck")} />
    </>
  );
}

// Whether the window offers `screen` now.
function offered(screen: Screen, hasSession: boolean): boolean {
  if (PRE_SESSION.includes(screen)) {
    return !hasSession;
  }
  if (NEEDS_SESSION.includes(screen)) {
    return hasSession;
  }
  return true;
}

export type ScreenProps = { active: boolean; titleId: string };
