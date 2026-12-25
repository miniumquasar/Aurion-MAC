import type { Screen } from "../App";

// The way round the window: stages on the rail, modules in the panel, and
// the screens of a module as its views. A module with no view has no engine
// in the kernel yet; it is listed so that the whole product has one map, and
// it opens a page that says so and shows no figure.

export type IconName =
  | "clients"
  | "inbox"
  | "record"
  | "comply"
  | "analyse"
  | "plan"
  | "model"
  | "allocate"
  | "control"
  | "start";

export type View = { screen: Exclude<Screen, "postings">; label: string; key?: string };

export type Module = {
  id: string;
  label: string;
  // Empty when the kernel has no engine for the module.
  views: View[];
  // What the module will do, shown on its "not built yet" page.
  covers?: string;
};

export type Stage = {
  id: string;
  label: string;
  // The stage number of the six-stage map; the others have none.
  number?: string;
  icon: IconName;
  summary: string;
  modules: Module[];
};

const RECORD: Stage = {
  id: "record",
  label: "Record",
  number: "1",
  icon: "record",
  summary: "Capture, sub-ledgers, close and statements",
  modules: [
    {
      id: "banking",
      label: "Banking",
      views: [
        { screen: "reconcile", label: "Reconcile", key: "E" },
        { screen: "bank_import", label: "Import statement", key: "M" },
        { screen: "exchange", label: "OmniFinance import" },
        { screen: "batch_coding", label: "Code lines", key: "Q" },
        { screen: "bank_document", label: "Spend and receive", key: "K" },
        { screen: "bank_transfer", label: "Transfer", key: "F" },
      ],
    },
    {
      id: "sales",
      label: "Sales",
      views: [
        { screen: "sales_invoice", label: "Invoice", key: "I" },
        { screen: "receivables", label: "Receivables", key: "V" },
        { screen: "aged_receivables", label: "Aged receivables", key: "A" },
        { screen: "receipts", label: "Receipts and payments", key: "R" },
      ],
    },
    {
      id: "purchases",
      label: "Purchases",
      views: [
        { screen: "supplier_bill", label: "Bill", key: "B" },
        { screen: "payables", label: "Payables", key: "P" },
        { screen: "aged_payables", label: "Aged payables", key: "D" },
      ],
    },
    {
      id: "ledger",
      label: "Ledger",
      views: [
        { screen: "journal", label: "Journal entry", key: "2" },
        { screen: "trial_balance", label: "Trial balance", key: "3" },
        { screen: "search", label: "Search postings" },
        { screen: "accounts", label: "Accounts", key: "1" },
        { screen: "contacts", label: "Contacts", key: "C" },
        { screen: "tax_codes", label: "Tax codes", key: "T" },
        { screen: "fx_rates", label: "Exchange rates" },
        { screen: "tracking", label: "Tracking", key: "X" },
        { screen: "opening_balances", label: "Opening balances", key: "O" },
        { screen: "attachments", label: "Attachments", key: "Z" },
      ],
    },
    {
      id: "close",
      label: "Close",
      views: [
        { screen: "close", label: "Month-end", key: "W" },
        { screen: "periods", label: "Periods and lock", key: "L" },
        { screen: "year_end", label: "Year-end", key: "Y" },
        { screen: "slices", label: "Management slices", key: "G" },
      ],
    },
    {
      id: "statements",
      label: "Financial statements",
      views: [
        { screen: "profit_and_loss", label: "Profit and loss", key: "5" },
        { screen: "balance_sheet", label: "Balance sheet", key: "6" },
      ],
    },
    { id: "command_centre", label: "Command centre", views: [{ screen: "command_centre", label: "Command centre", key: "F1" }] },
    { id: "spend", label: "Spend", views: [{ screen: "spend", label: "Spend review", key: "F2" }] },
    { id: "assets", label: "Assets and schedules", views: [{ screen: "fixed_assets", label: "Fixed assets", key: "'" }] },
    { id: "revenue", label: "Revenue recognition", views: [{ screen: "revenue_recognition", label: "Contracts", key: "F12" }] },
    { id: "consolidation", label: "Consolidation", views: [{ screen: "consolidation", label: "Group worksheet" }, { screen: "group_book", label: "Group book" }] },
  ],
};

const COMPLY: Stage = {
  id: "comply",
  label: "Comply",
  number: "2",
  icon: "comply",
  summary: "Returns, statutory periods and the rules in force",
  modules: [
    {
      id: "tax",
      label: "Tax and filings",
      views: [
        { screen: "return", label: "VAT return draft", key: "H" },
        { screen: "statutory", label: "Statutory periods", key: "S" },
        { screen: "packs", label: "Packs and rates", key: "N" },
      ],
    },
    {
      id: "accountant_checklist",
      label: "Accountant's checklist",
      views: [{ screen: "accountant_checklist", label: "Checks and decisions" }],
    },
    { id: "corporate_tax", label: "Corporate tax", views: [{ screen: "corporate_tax", label: "Tax computation" }] },
    { id: "transfer_pricing", label: "Transfer pricing", views: [{ screen: "transfer_pricing", label: "Policies and tests" }] },
    { id: "continuous_audit", label: "Continuous audit", views: [{ screen: "continuous_audit", label: "Continuous audit", key: "/" }] },
    { id: "controls", label: "Controls", views: [{ screen: "controls", label: "Controls" }] },
    { id: "sealed_ledger", label: "Sealed ledger", views: [{ screen: "sealed_ledger", label: "Sealed and received" }] },
  ],
};

const ANALYSE: Stage = {
  id: "analyse",
  label: "Analyse",
  number: "3",
  icon: "analyse",
  summary: "Ratios, trends and what moved",
  modules: [
    { id: "ratios", label: "Ratios and diagnostics", views: [{ screen: "ratios", label: "Ratios", key: "-" }] },
    { id: "trends", label: "Trends and comparisons", views: [{ screen: "charts", label: "Charts", key: "=" }] },
    { id: "flux", label: "Flux review", views: [{ screen: "flux", label: "Flux review", key: "," }] },
    { id: "bridges", label: "Bridges", views: [{ screen: "bridges", label: "Revenue bridge" }] },
    { id: "earnings_quality", label: "Earnings quality", views: [{ screen: "earnings_quality", label: "Earnings quality", key: "F3" }] },
    { id: "unit_economics", label: "Unit economics", views: [{ screen: "unit_economics", label: "Unit economics" }] },
    { id: "benchmarks", label: "Benchmarks", views: [{ screen: "benchmarks", label: "Peer comparison" }] },
    { id: "board_pack", label: "Board pack", views: [{ screen: "board_pack", label: "Board pack", key: "F5" }] },
  ],
};

const PLAN: Stage = {
  id: "plan",
  label: "Plan",
  number: "4",
  icon: "plan",
  summary: "Budgets, forecasts and treasury",
  modules: [
    { id: "forecast", label: "Rolling forecast", views: [{ screen: "forecast", label: "Rolling forecast", key: "F9" }] },
    { id: "budgets", label: "Budgets", views: [{ screen: "budgets", label: "Budget against actual", key: ";" }] },
    { id: "drivers", label: "Drivers", views: [{ screen: "drivers", label: "Drivers" }] },
    { id: "scenarios", label: "Scenarios", views: [{ screen: "scenarios", label: "Scenarios", key: "F10" }] },
    { id: "treasury", label: "Treasury", views: [{ screen: "treasury", label: "Liquidity and covenants", key: "F11" }] },
    { id: "three_statement", label: "Three-statement model", views: [{ screen: "three_statement", label: "Three statements", key: "." }] },
    { id: "forecast_accuracy", label: "Forecast accuracy", views: [{ screen: "forecast_accuracy", label: "Forecast accuracy" }] },
  ],
};

const MODEL: Stage = {
  id: "model",
  label: "Model",
  number: "5",
  icon: "model",
  summary: "Risk, valuation and fair value",
  modules: [
    { id: "risk_lab", label: "Risk lab", views: [{ screen: "risk_lab", label: "Simulations" }] },
    { id: "stress", label: "Stress tests", views: [{ screen: "stress", label: "Stress tests" }] },
    { id: "credit_risk", label: "Credit risk", views: [{ screen: "credit_risk", label: "Expected credit loss", key: "F6" }] },
    { id: "market_risk", label: "Market risk", views: [{ screen: "market_risk", label: "Rate and currency exposure" }] },
    { id: "valuation", label: "Valuation", views: [{ screen: "valuation", label: "Valuation range" }] },
    { id: "fair_value", label: "Fair value", views: [{ screen: "fair_value", label: "Measurements" }] },
    { id: "model_register", label: "Model register", views: [{ screen: "model_register", label: "Model register" }] },
  ],
};

const ALLOCATE: Stage = {
  id: "allocate",
  label: "Allocate",
  number: "6",
  icon: "allocate",
  summary: "Capital decisions",
  modules: [
    { id: "capital_allocation", label: "Capital allocation", views: [{ screen: "capital_allocation", label: "Ranked projects", key: "F8" }] },
    { id: "capital_projects", label: "Capital projects", views: [{ screen: "capital_projects", label: "Project appraisal", key: "F7" }] },
    { id: "returns", label: "Returns and EVA", views: [{ screen: "returns_eva", label: "Returns and EVA" }] },
    { id: "pricing", label: "Pricing and margins", views: [{ screen: "pricing", label: "Pricing and margins" }] },
    { id: "mergers", label: "Mergers and acquisitions", views: [{ screen: "mergers", label: "Earnings effect" }] },
    { id: "capital_structure", label: "Capital structure", views: [{ screen: "capital_structure", label: "Cost of capital" }] },
    { id: "shareholder_returns", label: "Shareholder returns", views: [{ screen: "shareholder_returns", label: "Dividends and buy-backs" }] },
  ],
};

const INBOX: Stage = {
  id: "inbox",
  label: "Inbox",
  icon: "inbox",
  summary: "Prepared work waiting for a person",
  modules: [{ id: "needs_you", label: "Needs you", views: [{ screen: "home", label: "Home", key: "`" }, { screen: "proposals", label: "Proposals", key: "0" }] }],
};

const CLIENTS: Stage = {
  id: "clients",
  label: "Clients",
  icon: "clients",
  summary: "The client vaults on this computer",
  modules: [
    { id: "library", label: "Client library", views: [{ screen: "library", label: "Library", key: "J" }] },
    { id: "practice_console", label: "Practice console", views: [{ screen: "practice_console", label: "Practice console" }] },
    { id: "registers", label: "Practice registers", views: [{ screen: "registers", label: "Registers" }] },
  ],
};

const CONTROL_OPEN: Module[] = [
  { id: "access", label: "Roles and access", views: [{ screen: "users", label: "Users", key: "U" }] },
  { id: "continuity", label: "Backup and restore", views: [{ screen: "vault", label: "Backup and restore", key: "9" }] },
  { id: "selfcheck", label: "Self-check", views: [{ screen: "selfcheck", label: "Self-check", key: "4" }] },
  { id: "automations", label: "Automations", views: [{ screen: "automations", label: "Recurring journals", key: "]" }] },
  { id: "treatment_skills", label: "Treatment skills", views: [{ screen: "treatment_skills", label: "Treatment skills", key: "[" }] },
  { id: "audit_log", label: "Audit log", views: [{ screen: "audit_log", label: "Audit log", key: "\\" }] },
  { id: "integrations", label: "Integrations", views: [{ screen: "integrations", label: "File exchanges" }] },
  { id: "licence", label: "Licence", views: [{ screen: "licence", label: "Licence" }] },
];

const CONTROL: Stage = {
  id: "control",
  label: "Control",
  icon: "control",
  summary: "Access, continuity and the checks on the books",
  modules: CONTROL_OPEN,
};

const START: Stage = {
  id: "start",
  label: "Start",
  icon: "start",
  summary: "Open a client vault or make a new one",
  modules: [
    { id: "open", label: "Open a vault", views: [{ screen: "open_vault", label: "Open vault", key: "8" }] },
    { id: "create", label: "Create a vault", views: [{ screen: "create_vault", label: "Create vault", key: "7" }] },
  ],
};

const CONTROL_CLOSED: Stage = {
  ...CONTROL,
  modules: [
    { id: "continuity", label: "Backup and restore", views: [{ screen: "vault", label: "Backup and restore", key: "9" }] },
    { id: "packs_closed", label: "Packs and rates", views: [{ screen: "packs", label: "Packs and rates", key: "N" }] },
    { id: "selfcheck", label: "Self-check", views: [{ screen: "selfcheck", label: "Self-check", key: "4" }] },
    { id: "licence", label: "Licence", views: [{ screen: "licence", label: "Licence" }] },
  ],
};

// The stages the rail offers. With no vault open only the screens that need
// none are reachable; the six stages belong to a client's books.
export function stagesFor(hasSession: boolean): Stage[] {
  return hasSession
    ? [CLIENTS, INBOX, RECORD, COMPLY, ANALYSE, PLAN, MODEL, ALLOCATE, CONTROL]
    : [START, CLIENTS, CONTROL_CLOSED];
}

export type Place = { stage: Stage; module: Module };

// Where `screen` lives. The first module that lists it wins.
export function placeOf(stages: Stage[], screen: Screen): Place | undefined {
  for (const stage of stages) {
    for (const module of stage.modules) {
      if (module.views.some((view) => view.screen === screen)) {
        return { stage, module };
      }
    }
  }
  return undefined;
}

export function findModule(stages: Stage[], stageId: string, moduleId: string): Place | undefined {
  const stage = stages.find((candidate) => candidate.id === stageId);
  const module = stage?.modules.find((candidate) => candidate.id === moduleId);
  return stage !== undefined && module !== undefined ? { stage, module } : undefined;
}

export function isBuilt(module: Module): boolean {
  return module.views.length > 0;
}

// What a stage opens: its first module with a view, else its first module.
export function entryOf(stage: Stage): Module | undefined {
  return stage.modules.find(isBuilt) ?? stage.modules[0];
}
