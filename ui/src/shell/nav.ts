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
        { screen: "accounts", label: "Accounts", key: "1" },
        { screen: "contacts", label: "Contacts", key: "C" },
        { screen: "tax_codes", label: "Tax codes", key: "T" },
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
    { id: "command_centre", label: "Command centre", views: [], covers: "Cash, profit, close progress and what needs a person, on one page." },
    { id: "spend", label: "Spend", views: [], covers: "Coding at the point of spend, receipts still missing and unusual items." },
    { id: "assets", label: "Assets and schedules", views: [], covers: "Fixed assets, depreciation, prepayment and accrual schedules." },
    { id: "revenue", label: "Revenue recognition", views: [], covers: "Contracts, performance obligations and the revenue each period recognises." },
    { id: "consolidation", label: "Consolidation", views: [], covers: "Several entities in one group: eliminations, intercompany matching and translation." },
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
    { id: "corporate_tax", label: "Corporate tax", views: [], covers: "The corporation tax computation and deferred tax, prepared for a person to file." },
    { id: "transfer_pricing", label: "Transfer pricing", views: [], covers: "Intercompany pricing policies and the evidence behind them." },
    { id: "continuous_audit", label: "Continuous audit", views: [], covers: "Tests run over every journal, with the entries they hold for review." },
    { id: "controls", label: "Controls", views: [], covers: "The control framework, its tests and the certification that rests on them." },
    { id: "sealed_ledger", label: "Sealed ledger", views: [], covers: "Intercompany invoices sealed and acknowledged by both entities." },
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
    { id: "flux", label: "Flux review", views: [], covers: "Period-on-period movements over a threshold, each with its explanation." },
    { id: "bridges", label: "Bridges", views: [], covers: "Price, volume and mix bridges that add up to the movement they explain." },
    { id: "earnings_quality", label: "Earnings quality", views: [], covers: "Distress and manipulation scores with the figures behind them." },
    { id: "unit_economics", label: "Unit economics", views: [], covers: "Margin by customer, product and channel." },
    { id: "benchmarks", label: "Benchmarks", views: [], covers: "Comparison with a licensed peer data set." },
    { id: "board_pack", label: "Board pack", views: [], covers: "The month's statements, ratios and commentary as one document." },
  ],
};

const PLAN: Stage = {
  id: "plan",
  label: "Plan",
  number: "4",
  icon: "plan",
  summary: "Budgets, forecasts and treasury",
  modules: [
    { id: "forecast", label: "Rolling forecast", views: [], covers: "A driver-based forecast with versions. A forecast is never posted." },
    { id: "budgets", label: "Budgets", views: [], covers: "Budget versions held beside the books. They never feed a statutory report." },
    { id: "drivers", label: "Drivers", views: [], covers: "The named drivers a forecast is built from, each with a source and a date." },
    { id: "scenarios", label: "Scenarios", views: [], covers: "Scenario projections set side by side." },
    { id: "treasury", label: "Treasury", views: [], covers: "Liquidity, facilities and covenant headroom." },
    { id: "three_statement", label: "Three-statement model", views: [], covers: "Profit and loss, balance sheet and cash flow, linked." },
    { id: "forecast_accuracy", label: "Forecast accuracy", views: [], covers: "How earlier forecasts compared with what happened." },
  ],
};

const MODEL: Stage = {
  id: "model",
  label: "Model",
  number: "5",
  icon: "model",
  summary: "Risk, valuation and fair value",
  modules: [
    { id: "risk_lab", label: "Risk lab", views: [], covers: "Simulation of the forecast under uncertainty." },
    { id: "stress", label: "Stress tests", views: [], covers: "Named shocks applied to the forecast." },
    { id: "credit_risk", label: "Credit risk", views: [], covers: "Expected credit loss on receivables." },
    { id: "market_risk", label: "Market risk", views: [], covers: "Currency and rate exposure." },
    { id: "valuation", label: "Valuation", views: [], covers: "A valuation range by method, with the assumptions each method stands on." },
    { id: "fair_value", label: "Fair value", views: [], covers: "Fair-value measurements, their level and their inputs." },
    { id: "model_register", label: "Model register", views: [], covers: "Every model, its owner, its version and its last review." },
  ],
};

const ALLOCATE: Stage = {
  id: "allocate",
  label: "Allocate",
  number: "6",
  icon: "allocate",
  summary: "Capital decisions",
  modules: [
    { id: "capital_allocation", label: "Capital allocation", views: [], covers: "Capital proposals ranked against one another." },
    { id: "capital_projects", label: "Capital projects", views: [], covers: "Project appraisal: net present value, return and payback." },
    { id: "returns", label: "Returns and EVA", views: [], covers: "Return on capital and economic profit." },
    { id: "pricing", label: "Pricing and margins", views: [], covers: "Price and margin by product and customer." },
    { id: "mergers", label: "Mergers and acquisitions", views: [], covers: "The earnings effect of a deal." },
    { id: "capital_structure", label: "Capital structure", views: [], covers: "Debt, equity and the cost of capital." },
    { id: "shareholder_returns", label: "Shareholder returns", views: [], covers: "Dividends and buy-backs against distributable reserves." },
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
    { id: "practice_console", label: "Practice console", views: [], covers: "Close status, review queue and requests across every client." },
  ],
};

const CONTROL_OPEN: Module[] = [
  { id: "access", label: "Roles and access", views: [{ screen: "users", label: "Users", key: "U" }] },
  { id: "continuity", label: "Backup and restore", views: [{ screen: "vault", label: "Backup and restore", key: "9" }] },
  { id: "selfcheck", label: "Self-check", views: [{ screen: "selfcheck", label: "Self-check", key: "4" }] },
  { id: "automations", label: "Automations", views: [], covers: "Repeated work prepared from the treatments a person has confirmed, for a person to release." },
  { id: "treatment_skills", label: "Treatment skills", views: [], covers: "The treatments learned for this client type: when, then, because." },
  { id: "audit_log", label: "Audit log", views: [], covers: "Every act on the books, who made it and the evidence, as a list to filter." },
  { id: "integrations", label: "Integrations", views: [], covers: "Connections to other systems. The air-gap is on unless the owner turns it off." },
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
