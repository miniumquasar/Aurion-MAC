import { Fragment, useCallback, useEffect, useMemo, useState } from "react";

import { AccountsScreen } from "./AccountsScreen";
import { AgedListScreen } from "./AgedListScreen";
import { AttachmentsScreen } from "./AttachmentsScreen";
import { AuditLogScreen } from "./AuditLogScreen";
import { AutomationsScreen } from "./AutomationsScreen";
import { BankDocumentScreen } from "./BankDocumentScreen";
import { BankImportScreen } from "./BankImportScreen";
import { ExchangeScreen } from "./ExchangeScreen";
import { BankTransferScreen } from "./BankTransferScreen";
import { BatchCodingScreen } from "./BatchCodingScreen";
import { BenchmarksScreen } from "./BenchmarksScreen";
import { BoardPackScreen } from "./BoardPackScreen";
import { BridgesScreen } from "./BridgesScreen";
import { BudgetsScreen } from "./BudgetsScreen";
import { CloseScreen } from "./CloseScreen";
import { CommandCentreScreen } from "./CommandCentreScreen";
import { ContinuousAuditScreen } from "./ContinuousAuditScreen";
import { ContactsScreen } from "./ContactsScreen";
import { ControlsScreen } from "./ControlsScreen";
import { CorporateTaxScreen } from "./CorporateTaxScreen";
import { CreateVaultScreen } from "./CreateVaultScreen";
import { CapitalAllocationScreen, CapitalProjectsScreen } from "./CapitalProjectsScreen";
import { CapitalStructureScreen, ReturnsScreen } from "./CapitalReturnsScreen";
import { CreditRiskScreen } from "./CreditRiskScreen";
import { EarningsQualityScreen } from "./EarningsQualityScreen";
import { FairValueScreen } from "./FairValueScreen";
import { FixedAssetsScreen } from "./FixedAssetsScreen";
import { DriversScreen, ForecastScreen } from "./ForecastScreen";
import { FluxReviewScreen } from "./FluxReviewScreen";
import type { DrillTargetRecord } from "./generated/DrillTargetRecord";
import { HomeScreen } from "./HomeScreen";
import { JournalScreen } from "./JournalScreen";
import { LibraryScreen } from "./LibraryScreen";
import { ModelRegisterScreen } from "./ModelRegisterScreen";
import { OpenVaultScreen } from "./OpenVaultScreen";
import { OpeningBalanceScreen } from "./OpeningBalanceScreen";
import { PacksScreen } from "./PacksScreen";
import { PayablesScreen } from "./PayablesScreen";
import { PeriodsScreen } from "./PeriodsScreen";
import { PostingListScreen } from "./PostingListScreen";
import { PracticeConsoleScreen } from "./PracticeConsoleScreen";
import { RegistersScreen } from "./RegistersScreen";
import { AccountantChecklistScreen } from "./AccountantChecklistScreen";
import { LicenceScreen } from "./LicenceScreen";
import { IntegrationsScreen } from "./IntegrationsScreen";
import { PricingScreen } from "./PricingScreen";
import { ProposalsScreen } from "./ProposalsScreen";
import { ChartsScreen } from "./ChartsScreen";
import { RatiosScreen } from "./RatiosScreen";
import { ReconcileScreen } from "./ReconcileScreen";
import { ReceiptScreen } from "./ReceiptScreen";
import { ReceivablesScreen } from "./ReceivablesScreen";
import { RevenueRecognitionScreen } from "./RevenueRecognitionScreen";
import { SalesInvoiceScreen } from "./SalesInvoiceScreen";
import { ForecastAccuracyScreen, ScenariosScreen, StressTestsScreen } from "./ScenariosScreen";
import { SelfcheckScreen } from "./SelfcheckScreen";
import { MarketRiskScreen } from "./MarketRiskScreen";
import { MergersScreen } from "./MergersScreen";
import { ShareholderReturnsScreen } from "./ShareholderReturnsScreen";
import { SlicesScreen } from "./SlicesScreen";
import { SpendScreen } from "./SpendScreen";
import { ReturnScreen } from "./ReturnScreen";
import { RiskLabScreen } from "./RiskLabScreen";
import { findModule, placeOf, stagesFor } from "./shell/nav";
import { NotBuilt } from "./shell/NotBuilt";
import { Shell } from "./shell/Shell";
import { StatutoryScreen } from "./StatutoryScreen";
import { useAppState } from "./session";
import { StatementScreen } from "./StatementScreen";
import { SupplierBillScreen } from "./SupplierBillScreen";
import { TaxCodesScreen } from "./TaxCodesScreen";
import { FxRatesScreen } from "./FxRatesScreen";
import { GroupBookScreen } from "./GroupBookScreen";
import { ThreeStatementScreen } from "./ThreeStatementScreen";
import { TreasuryScreen } from "./TreasuryScreen";
import { TreatmentSkillsScreen } from "./TreatmentSkillsScreen";
import { TrackingScreen } from "./TrackingScreen";
import { TransferPricingScreen } from "./TransferPricingScreen";
import { SealedLedgerScreen } from "./SealedLedgerScreen";
import { SearchScreen } from "./SearchScreen";
import { ConsolidationScreen } from "./ConsolidationScreen";
import { TrialBalanceScreen } from "./TrialBalanceScreen";
import { UnitEconomicsScreen } from "./UnitEconomicsScreen";
import { UsersScreen } from "./UsersScreen";
import { ValuationScreen } from "./ValuationScreen";
import { VaultScreen } from "./VaultScreen";
import { YearEndScreen } from "./YearEndScreen";

export type Screen =
  | "accounts"
  | "journal"
  | "contacts"
  | "tax_codes"
  | "fx_rates"
  | "group_book"
  | "treatment_skills"
  | "automations"
  | "audit_log"
  | "budgets"
  | "continuous_audit"
  | "controls"
  | "capital_allocation"
  | "capital_projects"
  | "capital_structure"
  | "returns_eva"
  | "pricing"
  | "shareholder_returns"
  | "mergers"
  | "corporate_tax"
  | "transfer_pricing"
  | "sealed_ledger"
  | "consolidation"
  | "drivers"
  | "forecast"
  | "forecast_accuracy"
  | "scenarios"
  | "stress"
  | "risk_lab"
  | "credit_risk"
  | "market_risk"
  | "valuation"
  | "fair_value"
  | "model_register"
  | "fixed_assets"
  | "revenue_recognition"
  | "flux"
  | "bridges"
  | "benchmarks"
  | "three_statement"
  | "treasury"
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
  | "exchange"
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
  | "home"
  | "command_centre"
  | "spend"
  | "earnings_quality"
  | "unit_economics"
  | "board_pack"
  | "ratios"
  | "charts"
  | "users"
  | "selfcheck"
  | "postings"
  | "search"
  | "create_vault"
  | "open_vault"
  | "packs"
  | "library"
  | "practice_console"
  | "registers"
  | "accountant_checklist"
  | "licence"
  | "integrations"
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

const PRE_SESSION: Screen[] = ["create_vault", "open_vault"];
const NEEDS_SESSION: Screen[] = ["accounts", "journal", "contacts", "tax_codes", "fx_rates", "sales_invoice", "supplier_bill", "payables", "receipts", "receivables", "aged_receivables", "aged_payables", "bank_document", "bank_transfer", "bank_import", "exchange", "batch_coding", "reconcile", "opening_balances", "tracking", "attachments", "trial_balance", "profit_and_loss", "balance_sheet", "periods", "statutory", "return", "slices", "year_end", "close", "proposals", "home", "ratios", "charts", "users", "postings", "search", "treatment_skills", "automations", "audit_log", "budgets", "fixed_assets", "revenue_recognition", "flux", "bridges", "benchmarks", "three_statement", "continuous_audit", "controls", "credit_risk", "market_risk", "valuation", "fair_value", "model_register", "capital_projects", "capital_allocation", "capital_structure", "returns_eva", "pricing", "shareholder_returns", "mergers", "corporate_tax", "transfer_pricing", "sealed_ledger", "consolidation", "group_book", "forecast", "drivers", "scenarios", "forecast_accuracy", "stress", "risk_lab", "treasury", "command_centre", "spend", "earnings_quality", "unit_economics", "board_pack", "integrations"];

// Alt+1 to Alt+9, Alt+C, Alt+T, Alt+I, Alt+B, Alt+P, Alt+R, Alt+V, Alt+A, Alt+D, Alt+K, Alt+F, Alt+M, Alt+Q, Alt+E, Alt+O, Alt+X, Alt+Z, Alt+L, Alt+S, Alt+G, Alt+H, Alt+Y, Alt+W, Alt+0, Alt+U, Alt+J, Alt+N, Alt+F1, Alt+F2, Alt+F3, Alt+F5, Alt+F6, Alt+F7, Alt+F8, Alt+F9, Alt+F10, Alt+F11 and Alt+F12 by physical key: on macOS, Option+1 types a symbol, so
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
  Backquote: "home",
  BracketLeft: "treatment_skills",
  BracketRight: "automations",
  Backslash: "audit_log",
  Semicolon: "budgets",
  Quote: "fixed_assets",
  F1: "command_centre",
  F2: "spend",
  F3: "earnings_quality",
  F5: "board_pack",
  F6: "credit_risk",
  F7: "capital_projects",
  F8: "capital_allocation",
  F9: "forecast",
  F10: "scenarios",
  F11: "treasury",
  F12: "revenue_recognition",
  Comma: "flux",
  Slash: "continuous_audit",
  Period: "three_statement",
  Minus: "ratios",
  Equal: "charts",
  KeyU: "users",
  KeyN: "packs",
};

export function titleId(screen: Screen): string {
  return `title-${screen}`;
}

const UNBUILT_TITLE = "title-unbuilt";

// The window: the shell and the screens. Every screen stays mounted, so a
// half-typed journal and its idempotency key survive a switch; the inactive
// ones are hidden.
export function App() {
  const { session, openPath } = useAppState();
  const sessionId = session?.session_id;
  const [screen, setScreen] = useState<Screen>("open_vault");
  const [switches, setSwitches] = useState(0);
  const [drill, setDrill] = useState<DrillRequest | undefined>(undefined);
  // The element that takes focus after the next switch, set when the
  // Posting list hands the person back to the cell they opened.
  const [refocus, setRefocus] = useState<string | undefined>(undefined);

  // The module with no engine whose page is shown in place of a screen.
  const [unbuilt, setUnbuilt] = useState<{ stageId: string; moduleId: string } | undefined>(undefined);

  const show = useCallback((next: Screen) => {
    setUnbuilt(undefined);
    setScreen(next);
    setSwitches((count) => count + 1);
  }, []);

  const showModule = useCallback((stageId: string, moduleId: string) => {
    setUnbuilt({ stageId, moduleId });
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
    setUnbuilt(undefined);
    if (sessionId !== undefined && PRE_SESSION.includes(screen)) {
      show("home");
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
      document.getElementById(unbuilt === undefined ? titleId(screen) : UNBUILT_TITLE)?.focus();
    }
  }, [screen, switches, unbuilt]);

  const openDrill = useCallback(
    (request: DrillRequest) => {
      setDrill(request);
      show("postings");
    },
    [show],
  );

  // A folder the Practice console hands to the Library, which asks its passphrase.
  const [libraryChoice, setLibraryChoice] = useState<{ path: string } | undefined>(undefined);
  const chooseClient = useCallback(
    (path: string) => {
      setLibraryChoice({ path });
      show("library");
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

  const stages = useMemo(() => stagesFor(sessionId !== undefined), [sessionId]);
  const unbuiltPlace = unbuilt === undefined ? undefined : findModule(stages, unbuilt.stageId, unbuilt.moduleId);
  // The Posting list belongs to the screen whose cell opened it.
  const place = unbuiltPlace ?? placeOf(stages, screen === "postings" && drill !== undefined ? drill.back : screen);
  // While the page of an unbuilt module is up, no screen is the active one.
  const on = (candidate: Screen) => unbuiltPlace === undefined && screen === candidate;
  return (
    <Shell
      stages={stages}
      place={place}
      screen={screen}
      onScreenPage={unbuiltPlace === undefined}
      session={session}
      vaultPath={openPath}
      moves={switches}
      onScreen={show}
      onModule={showModule}
    >
      {unbuiltPlace === undefined ? null : <NotBuilt place={unbuiltPlace} titleId={UNBUILT_TITLE} />}
      {/* The licence belongs to the installation, so its screen stays open with or without a vault. */}
      <LicenceScreen active={on("licence")} titleId={titleId("licence")} />
      {sessionId === undefined ? (
        <>
          <CreateVaultScreen active={on("create_vault")} titleId={titleId("create_vault")} />
          <OpenVaultScreen active={on("open_vault")} titleId={titleId("open_vault")} />
        </>
      ) : (
        // A new session remounts every ledger screen: none keeps what it
        // read from another vault.
        <Fragment key={sessionId}>
          <AccountsScreen active={on("accounts")} titleId={titleId("accounts")} />
          <JournalScreen active={on("journal")} titleId={titleId("journal")} />
          <ContactsScreen active={on("contacts")} titleId={titleId("contacts")} />
          <TaxCodesScreen active={on("tax_codes")} titleId={titleId("tax_codes")} />
          <FxRatesScreen active={on("fx_rates")} titleId={titleId("fx_rates")} />
          <GroupBookScreen active={on("group_book")} titleId={titleId("group_book")} />
          <TreatmentSkillsScreen active={on("treatment_skills")} titleId={titleId("treatment_skills")} />
          <AutomationsScreen active={on("automations")} titleId={titleId("automations")} />
          <AuditLogScreen active={on("audit_log")} titleId={titleId("audit_log")} />
          <BudgetsScreen active={on("budgets")} titleId={titleId("budgets")} />
          <FixedAssetsScreen active={on("fixed_assets")} titleId={titleId("fixed_assets")} />
          <RevenueRecognitionScreen active={on("revenue_recognition")} titleId={titleId("revenue_recognition")} />
          <CreditRiskScreen active={on("credit_risk")} titleId={titleId("credit_risk")} />
          <MarketRiskScreen active={on("market_risk")} titleId={titleId("market_risk")} />
          <ValuationScreen active={on("valuation")} titleId={titleId("valuation")} />
          <FairValueScreen active={on("fair_value")} titleId={titleId("fair_value")} />
          <ModelRegisterScreen active={on("model_register")} titleId={titleId("model_register")} />
          <CapitalProjectsScreen active={on("capital_projects")} titleId={titleId("capital_projects")} />
          <CapitalAllocationScreen active={on("capital_allocation")} titleId={titleId("capital_allocation")} />
          <CapitalStructureScreen active={on("capital_structure")} titleId={titleId("capital_structure")} />
          <ReturnsScreen active={on("returns_eva")} titleId={titleId("returns_eva")} />
          <PricingScreen active={on("pricing")} titleId={titleId("pricing")} onNavigate={show} />
          <ShareholderReturnsScreen active={on("shareholder_returns")} titleId={titleId("shareholder_returns")} />
          <MergersScreen active={on("mergers")} titleId={titleId("mergers")} />
          <CorporateTaxScreen active={on("corporate_tax")} titleId={titleId("corporate_tax")} />
          <TransferPricingScreen active={on("transfer_pricing")} titleId={titleId("transfer_pricing")} />
          <SealedLedgerScreen active={on("sealed_ledger")} titleId={titleId("sealed_ledger")} />
          <ConsolidationScreen active={on("consolidation")} titleId={titleId("consolidation")} />
          <ForecastScreen active={on("forecast")} titleId={titleId("forecast")} />
          <DriversScreen active={on("drivers")} titleId={titleId("drivers")} />
          <ScenariosScreen active={on("scenarios")} titleId={titleId("scenarios")} />
          <ForecastAccuracyScreen active={on("forecast_accuracy")} titleId={titleId("forecast_accuracy")} />
          <StressTestsScreen active={on("stress")} titleId={titleId("stress")} />
          <RiskLabScreen active={on("risk_lab")} titleId={titleId("risk_lab")} />
          <TreasuryScreen active={on("treasury")} titleId={titleId("treasury")} />
          <FluxReviewScreen active={on("flux")} titleId={titleId("flux")} />
          <BridgesScreen active={on("bridges")} titleId={titleId("bridges")} onNavigate={show} />
          <BenchmarksScreen active={on("benchmarks")} titleId={titleId("benchmarks")} />
          <ContinuousAuditScreen active={on("continuous_audit")} titleId={titleId("continuous_audit")} />
          <ControlsScreen active={on("controls")} titleId={titleId("controls")} />
          <ThreeStatementScreen active={on("three_statement")} titleId={titleId("three_statement")} />
          <SalesInvoiceScreen active={on("sales_invoice")} titleId={titleId("sales_invoice")} />
          <SupplierBillScreen active={on("supplier_bill")} titleId={titleId("supplier_bill")} />
          <PayablesScreen active={on("payables")} titleId={titleId("payables")} />
          <ReceiptScreen active={on("receipts")} titleId={titleId("receipts")} />
          <ReceivablesScreen active={on("receivables")} titleId={titleId("receivables")} />
          <AgedListScreen
            side="receivable"
            screen="aged_receivables"
            active={on("aged_receivables")}
            titleId={titleId("aged_receivables")}
            onDrill={openDrill}
          />
          <AgedListScreen
            side="payable"
            screen="aged_payables"
            active={on("aged_payables")}
            titleId={titleId("aged_payables")}
            onDrill={openDrill}
          />
          <BankDocumentScreen active={on("bank_document")} titleId={titleId("bank_document")} />
          <BankTransferScreen active={on("bank_transfer")} titleId={titleId("bank_transfer")} />
          <BankImportScreen active={on("bank_import")} titleId={titleId("bank_import")} />
          <ExchangeScreen active={on("exchange")} titleId={titleId("exchange")} />
          <BatchCodingScreen active={on("batch_coding")} titleId={titleId("batch_coding")} />
          <ReconcileScreen active={on("reconcile")} titleId={titleId("reconcile")} />
          <OpeningBalanceScreen active={on("opening_balances")} titleId={titleId("opening_balances")} />
          <TrackingScreen active={on("tracking")} titleId={titleId("tracking")} />
          <AttachmentsScreen active={on("attachments")} titleId={titleId("attachments")} />
          <TrialBalanceScreen active={on("trial_balance")} titleId={titleId("trial_balance")} onDrill={openDrill} />
          <StatementScreen
            kind="profit_and_loss"
            active={on("profit_and_loss")}
            titleId={titleId("profit_and_loss")}
            onDrill={openDrill}
          />
          <StatementScreen
            kind="balance_sheet"
            active={on("balance_sheet")}
            titleId={titleId("balance_sheet")}
            onDrill={openDrill}
          />
          <PeriodsScreen active={on("periods")} titleId={titleId("periods")} />
          <StatutoryScreen active={on("statutory")} titleId={titleId("statutory")} />
          <ReturnScreen active={on("return")} titleId={titleId("return")} />
          <AccountantChecklistScreen active={on("accountant_checklist")} titleId={titleId("accountant_checklist")} onNavigate={show} />
          <SlicesScreen active={on("slices")} titleId={titleId("slices")} />
          <YearEndScreen active={on("year_end")} titleId={titleId("year_end")} />
          <CloseScreen active={on("close")} titleId={titleId("close")} />
          <HomeScreen active={on("home")} titleId={titleId("home")} onNavigate={show} />
          <CommandCentreScreen active={on("command_centre")} titleId={titleId("command_centre")} onNavigate={show} />
          <SpendScreen active={on("spend")} titleId={titleId("spend")} onNavigate={show} onDrill={openDrill} />
          <EarningsQualityScreen active={on("earnings_quality")} titleId={titleId("earnings_quality")} />
          <UnitEconomicsScreen active={on("unit_economics")} titleId={titleId("unit_economics")} onNavigate={show} />
          <BoardPackScreen active={on("board_pack")} titleId={titleId("board_pack")} />
          <ProposalsScreen active={on("proposals")} titleId={titleId("proposals")} />
          <RatiosScreen active={on("ratios")} titleId={titleId("ratios")} />
          <ChartsScreen active={on("charts")} titleId={titleId("charts")} />
          <UsersScreen active={on("users")} titleId={titleId("users")} />
          <SearchScreen active={on("search")} titleId={titleId("search")} onDrill={openDrill} />
          <PostingListScreen active={on("postings")} titleId={titleId("postings")} drill={drill} onBack={closeDrill} />
        </Fragment>
      )}
      <PacksScreen key={`packs-${sessionId ?? "no-vault"}`} active={on("packs")} titleId={titleId("packs")} />
      <LibraryScreen active={on("library")} titleId={titleId("library")} onNavigate={show} choice={libraryChoice} />
      <PracticeConsoleScreen active={on("practice_console")} titleId={titleId("practice_console")} onChoose={chooseClient} />
      <RegistersScreen active={on("registers")} titleId={titleId("registers")} />
      <IntegrationsScreen active={on("integrations")} titleId={titleId("integrations")} onNavigate={show} />
      <VaultScreen active={on("vault")} titleId={titleId("vault")} onNavigate={show} />
      <SelfcheckScreen active={on("selfcheck")} titleId={titleId("selfcheck")} />
    </Shell>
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
