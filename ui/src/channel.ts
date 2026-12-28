import { invoke } from "@tauri-apps/api/core";

import type { CommandArgs } from "./generated/CommandArgs";
import type { CommandResult } from "./generated/CommandResult";
import { currentSessionId } from "./session";

type ResultKind = CommandResult["result"];
type ResultValue<K extends ResultKind> = Extract<CommandResult, { result: K }>["value"];

export type Reply<T> = { ok: true; value: T } | { ok: false; code: string; detail?: string };

// The one call on the command channel. The kernel answers with the variant
// of CommandResult that the command returns, or rejects with a
// CommandFailure; either way the screen receives a Reply and never throws.
export async function send<K extends ResultKind>(
  request: CommandArgs,
  expected: K,
): Promise<Reply<ResultValue<K>>> {
  try {
    const reply = await invoke<CommandResult>("dispatch", { request, sessionId: currentSessionId() ?? null });
    if (reply.result !== expected) {
      return { ok: false, code: "ShapeInvalid" };
    }
    return { ok: true, value: reply.value as ResultValue<K> };
  } catch (error: unknown) {
    return failureOf(error);
  }
}

function failureOf(error: unknown): { ok: false; code: string; detail?: string } {
  if (typeof error === "object" && error !== null && "code" in error) {
    const { code } = error;
    if (typeof code === "string") {
      const detail = "detail" in error && typeof error.detail === "string" ? error.detail : undefined;
      return detail === undefined ? { ok: false, code } : { ok: false, code, detail };
    }
  }
  // Not a CommandFailure: the channel itself did not answer.
  return { ok: false, code: String(error) };
}

const MESSAGES: Record<string, string> = {
  CodeTaken: "Another account already has this code.",
  InvalidFlags:
    "These flags cannot go together: one control kind per account, retained earnings and restricted equity on Equity accounts only, and one active receivables or payables control account.",
  ShapeInvalid:
    "Something is missing or not in its form. Dates are YYYY-MM-DD, every line needs an account, a sales invoice needs an active customer, an amount above zero and a tax code, a quantity is above zero, at most four decimals, and a journal line has its amount in Debit or in Credit, not both.",
  Unbalanced: "The debits and the credits do not balance.",
  PassphraseRequired: "Moving the lock date back opens a locked period: re-enter your own password.",
  PassphraseWrong: "That password does not match yours. Nothing was changed.",
  RestoreCopyReadOnly: "The restored copy is open to look at only. Accept the restore before changing anything.",
  LiveVaultNewer:
    "The vault at the destination holds entries this backup lacks. Nothing was replaced. Restore to a new name to look at the backup.",
  ControlTotalsDiffer: "The file does not match the row count or totals you gave from the statement. Preview to see each difference; nothing was stored.",
  OfxUnreadable: "The file is not an OFX or QFX statement. Choose CSV for a file of columns.",
  Camt053Unreadable: "The file is not a CAMT.053 bank statement. Choose CSV for a file of columns.",
  QifUnreadable: "The file is not a QIF file: it does not start with !Type:. Choose CSV for a file of columns.",
  ExchangeUnreadable: "The file is not an OmniFinance batch: its first line must be the batch manifest.",
  ExchangeSchemaUnknown: "The batch is not in the aurion.v1 schema this version reads.",
  ExchangeCountDiffers: "The batch holds a different number of records than its manifest says. Nothing was stored.",
  ExchangeHashDiffers: "The records do not match the batch's hash; the file may be incomplete. Nothing was stored.",
  ExchangeOrganisationUnmapped: "Name the OmniFinance organisation this book is before the first batch.",
  ExchangeOrganisationSet: "This book is already mapped to another OmniFinance organisation.",
  ExchangeOtherOrganisation: "The batch belongs to another OmniFinance organisation. Nothing was stored.",
  ExchangeSequenceGap: "A batch is missing or out of order. Import the batches in sequence; nothing was stored.",
  ExchangePreviousHashDiffers: "The batch does not follow the last batch imported. Nothing was stored.",
  ExchangeBankMapped: "That OmniFinance bank account is already mapped; a mapping is never changed.",
  ExchangeBankUnmapped: "Map every OmniFinance bank account in the batch first. Nothing was stored.",
  ExchangeRecordInvalid: "A record in the batch is not a bank transaction. Nothing was stored.",
  ExchangeDraftNotOpen: "A chosen draft is no longer open. Reload the list.",
  PreviewStale: "The file, its columns or the stored lines changed since the preview. Preview again; nothing was stored.",
  ImportPreviewFirst: "Preview the file first: Import stores exactly what the preview showed.",
  DecisionInvalid: "A decision needs one of its choices, a reason, evidence and a valid effective date.",
  RiskUnresolved: "A critical risk on this work is open. Close it with a control, test evidence, a named decision and a dated scope first.",
  RiskCloseIncomplete: "A risk closes only with a control, test evidence, a named decision and the date its scope ends. Naming an owner does not close it.",
  LicenceReadOnly:
    "The licence term and its grace have ended, so the books are read-only. Reading, export, backup, restore and licence entry stay open. Enter a renewal under Control, Licence.",
  LicenceTrialEnded:
    "This vault's 60-day trial has ended, so its books are read-only. Reading, export, backup, restore and licence entry stay open. Enter a licence key under Control, Licence.",
  LicenceNotAKey: "This is not an AURION licence key, or not one this version reads.",
  LicenceMistyped: "A group of the key is mistyped. Check it against the key you were sent.",
  LicenceSignature: "The key is not signed by a licence key this version trusts. Nothing was kept.",
  LicenceWrongProduct: "The key is for another product.",
  LicenceRevoked: "This licence has been revoked. Nothing was kept.",
  LicenceOtherInstallation: "The key is bound to another installation. Send this installation's code to get a key for it.",
  LicenceStoreFailed: "The licence file in the application data folder could not be read or written.",
  LegalHold: "A legal hold stops removal of this record class. Release the hold in the retention register first.",
  EngagementMissing: "Record the engagement first: the client's authority, the permitted work and a conflict check.",
  OutsideEngagement: "The engagement does not permit this work. Change the engagement first.",
  ConflictUnresolved: "The engagement has an unresolved conflict. Record how it was resolved first.",
  IndependentReviewerRequired: "Under the two-person policy the named reviewer, who did not prepare it, finalises; or record an approved alternative in the engagement.",
  HandoffFileUnwritable: "The handoff file could not be written there, or a file of that name exists. Nothing was recorded.",
  RegistrationMissing: "Save the VAT registration number first: a handoff file names the registration it is for.",
  ReturnNotPrepared: "Prepare the return first: a handoff file carries a prepared return, never a live draft.",
  TaxCodeRequired: "A line has no tax code. Choose how it is treated for VAT (for wages or other costs outside VAT, an out-of-scope code); AURION never guesses.",
  GuidedChangeRequired: "This change goes through its guided step instead of a plain setting.",
  NotOnCashScheme: "The UK VAT scheme is not the cash accounting scheme, so there is nothing to leave.",
  ExitNotAtPeriodEnd: "The exit date is not the last day of a VAT period. Define the VAT period first, then leave on its last day.",
  OpeningNotConfirmed: "Preview the file, then confirm the business name before posting.",
  OpeningAlreadyPosted:
    "This book has an opening balance already. Reverse that one first; a book keeps one live opening balance.",
  AccountInactive: "A line posts to an inactive account.",
  NotADraft: "This draft is already posted.",
  AlreadyReversed: "This journal is already reversed.",
  ReversalOfReversal: "A reversal cannot itself be reversed.",
  InvalidAmount: "An amount is not written as digits with an optional decimal point, such as 1250.00.",
  TooManyDecimals: "An amount has more decimal places than the currency allows.",
  NotFound: "The record no longer exists.",
  StorageFailed: "The ledger file could not be opened or written.",
  Overflow: "An amount is too large.",
  CurrencyMismatch: "An amount is not in the currency of the book.",
  UnknownCurrency: "The currency of an amount is not known.",
  NoSession: "No vault is open. Create one or open one first.",
  PathRefused:
    "A vault cannot be opened here: it is on a network share or inside a cloud-sync folder, which can corrupt it. Choose a folder on this computer that no sync service watches.",
  PathExists: "A file or folder already exists at this path. Choose a path that is free.",
  HeldBy: "The vault is open in another process or window. Close it there first.",
  WrongKey: "The passphrase or the recovery key does not open this vault.",
  RecoveryKeyMistyped: "A group of the recovery key is mistyped. Check each group against the key you wrote down.",
  QuickCheckFailed: "The vault file is damaged. Restore a backup.",
  ChainBroken: "The audit trail of this vault is broken. Restore a backup.",
  SearchTextInvalid: "Type between 1 and 100 characters to search for.",
  ChainCut:
    "This vault holds less of its audit trail than when it was last closed on this computer, or the trail was rewritten. Restore a backup.",
  LedgerCheckFailed: "The books of this vault do not balance. Restore a backup.",
  SchemaNewer: "This vault was made by a newer version of AURION. Update AURION to open it.",
  SqliteTooOld: "The database library of this AURION build is too old to open vaults safely.",
  MigrationFailed: "The vault could not be brought up to date. It is unchanged; restore a backup if it will not open.",
  HashMismatch: "A hash does not match: the backup file or the pack file is damaged or was changed. Nothing was restored or installed.",
  NotABackup: "This file is not an AURION backup.",
  TargetExists: "A folder for this restore already exists. Nothing was restored.",
  TargetUnwritable: "The backup file could not be written there, or a file of that name exists.",
  VaultLocked: "The vault at the destination is open. Close it, then accept the restore.",
  ReplaceFailed:
    "The swap stopped between its two steps. Nothing was deleted: the old vault is complete under its replaced name and the restored copy under its staging name. Restore again from the same backup and remove the leftover staging folder by hand.",
  NoRestorePending: "This session is not a restored copy waiting to be accepted.",
  RedLine: "Only an Owner may do this.",
  AirGapOn: "The air-gap is On, so nothing can leave this machine.",
  DestinationNotAllowed: "That destination is not on the allow-list for this feature.",
  DestinationInvalid: "That destination cannot go on the allow-list: a local address is never listed.",
  SettingsUnwritable: "The air-gap setting could not be saved.",
  SlotNotBound: "This key belongs to no user of the vault.",
  UserDisabled: "This user is disabled.",
  SettingUnknown: "This setting is not one the vault knows.",
  SettingInvalid: "The value is not in the form of this setting.",
  PassphraseMismatch: "The two passphrases are not the same.",
  PassphraseEmpty: "Choose a passphrase.",
  FieldsMissing: "Fill in the path, the name and the Owner's name.",
  FieldsEmpty: "Fill in every field.",
  ClockNotSet: "The kernel has no clock; restart AURION.",
  UnknownCommand: "The kernel does not know this command.",
  TaxCodeRetired: "A tax code on a line is retired. Choose an active code.",
  AccountNotTaxControl: "The output and input tax accounts must be accounts with the Tax control flag.",
  TypeNotYetAvailable: "This kind of document is not available yet.",
  ControlAccountRule: "A receivables, payables or bank control account takes its own documents only (invoices, bills, receipts, payments and bank documents), not a manual journal.",
  RoundingNotChosen: "Choose the rounding mode and the rounding level; a tax code has no default.",
  PreviewFirst: "Save and preview the invoice first; only the draft that is shown can be posted.",
  UnitRefused: "The posting was stopped as a whole; nothing was written.",
  ExceedsOpenAmount: "The amount is more than what is still open on the receipt or payment, or on the invoice or bill.",
  SideMismatch: "A receipt can be allocated to an invoice, and a payment to a bill, and no other pairing is allowed.",
  AlreadyUnallocated: "This allocation was already cancelled.",
  TaxReleaseNotReversible: "A tax release cannot be reversed. Un-allocate the payment instead and the release is undone.",
  LiveAllocations: "This document has allocations. Un-allocate them first, then reverse it.",
  AccountNotBank: "The account is not a bank account. Choose an account with the Bank control flag.",
  AlreadyMatched: "A statement line or ledger item in this match is matched already. Remove that match first.",
  AmountMismatch: "The statement lines and the ledger items of a match must add up to the same amount.",
  NotMatched: "There is no live match to remove: it is unknown or was removed already.",
  ReconciliationFinalised: "A finalised reconciliation recorded this match. A finalised reconciliation is never changed.",
  AlreadyFinalised: "This reconciliation is finalised already.",
  EquationFails: "The ledger balance, less the ledger items not yet matched, is not the balance on the statement. Match more lines, or check the balance you typed.",
  LineAlreadyMatched: "This statement line is matched already.",
  CsvUnreadable: "The file could not be read as text, or a quoted cell is not closed.",
  DateLocked:
    "This date is in a locked period. To change it, move the lock date back on the Periods screen, with a reason and your own password.",
  NameTaken: "Another entry already has this name.",
  NothingAbove: "The first row has no row above to repeat.",
  FileUnreadable: "The file could not be read. Check the path, and that it is a file.",
  FileTooLarge: "The file is larger than 64 MiB, the most one attachment may be.",
  BlobMissing: "The attached file is missing from the vault. It is never repaired here; restore it from a backup.",
  BlobDamaged: "The attached file is damaged: it no longer matches its hash. It is never repaired here; restore it from a backup.",
  BlobReferenced: "A document still uses this file, so it was not removed.",
  NotAVault: "This window is not working in a vault.",
  NoFiscalYear:"No fiscal year contains this date. Create the fiscal year first.",
  NoAdjustmentPeriod: "This fiscal year has no adjustment period, so a posting cannot be marked as an adjustment.",
  AdjustmentPeriodNotAllowed: "The ledger policy does not allow a fiscal year with an adjustment period.",
  BackPostingRefused: "The ledger policy refuses a posting dated in a period whose following period has already ended.",
  StatutoryPeriodFinalised: "This date is in a Finalised statutory period, and this posting affects tax. Return the period to Open first.",
  CloseReversalRefused: "A year-end close is reversed only by reopening the year.",
  OverlapsYear: "This fiscal year overlaps another fiscal year.",
  YearTooLong: "This fiscal year is longer than the ledger policy allows.",
  OverlapsPeriod: "This statutory period overlaps another period of the same obligation.",
  InvalidRange: "The last day is before the first day.",
  RelaxationRefused: "A policy can be tightened, never relaxed.",
  MoveBackNotAllowed: "The ledger policy does not allow the lock date to move back.",
  BeforeUnreversedClose: "The lock date cannot go before a year-end close that has not been reversed. Reopen the year first.",
  ChecklistNotClear: "An item of the checklist fails, so the month cannot be closed. The failing items are named in the brackets.",
  KeyControlsOpen: "Key controls are overdue or failed, so the month cannot be certified; they are named in brackets.",
  UnobservableInput: "A level 1 or 2 measurement cannot rest on a significant unobservable input (named in brackets).",
  ChecklistChanged: "The books changed since this checklist was built. It is built again; read it, then close.",
  TransitionNotAllowed:"The statutory period does not move between these states.",
  YearAlreadyClosed: "This fiscal year is closed already.",
  NoRetainedEarningsAccount: "The chart has no active retained earnings account. Flag one equity account as retained earnings.",
  ReopenNotAllowed: "The ledger policy does not allow a closed year to be reopened.",
  YearNotClosed: "This fiscal year is not closed.",
  NoRate: "No exchange rate is recorded for this currency on or before this date. Record the rate first.",
  RateNotPositive: "An exchange rate is more than zero.",
  ScaleTooLarge: "An exchange rate has at most ten decimal places.",
  OverlayOff: "This feature is off for this vault. The Owner turns it on first.",
  SecondBookUnrecognised: "This vault keeps a second book, but this copy of AURION cannot recognise postings in it.",
  NothingToPost: "The two rates agree: there is no exchange difference to post.",
  AlreadyRealised: "The exchange difference of these two documents is already posted. Reverse it first to post it again.",
  NotAllocated: "Allocate the receipt or payment to the invoice or bill first.",
  StatutoryBookTarget: "An elimination belongs in a group book, never in an entity's own books.",
  SingleCountryMode: "A second book needs a multi-country vault; this vault is single-country.",
  ReasonRequired: "Write a reason.",
  SetChanged: "What you were shown has changed. Read it again, then retry.",
  ExceedsReserves: "No draft: the dividend exceeds the reserves at its date (by the amount in brackets).",
  LastOwner: "The vault must keep one active Owner with a passphrase slot. Make someone else an Owner first.",
  NotFinalised: "Only a finalised reconciliation can be reopened.",
  AlreadySuperseded: "This reconciliation was reopened already.",
  MappingInvalid: "Each column in the mapping must be a different column.",
  SignatureInvalid: "The pack is unsigned, signed by a key this AURION does not trust, or its signature does not match. Nothing was installed.",
  ManifestIncomplete: "The pack's manifest is missing a field it must have, or names a cartridge this AURION does not carry. Nothing was installed.",
  FormatNewer: "The pack was made for a newer AURION. Update AURION to use it. Nothing was installed.",
  UnknownModuleVersion: "The pack needs a version of the cartridge code that this AURION does not have. Nothing was installed.",
  UnexpectedMember: "The pack file holds a file it should not, or its files are in the wrong order, or it does not end in .aurpack. Nothing was installed.",
  Unreadable: "The pack file cannot be read. It may be cut short. Nothing was installed.",
  ContentInvalid: "A data file inside the pack does not make sense. Nothing was installed.",
  PackVersionExists: "This version of the pack is installed already.",
  PackStoreUnwritable: "The pack could not be saved in this computer's pack folder.",
  PackStoreNotSet: "This AURION has no pack folder.",
  PackNotVerified: "The pack is not installed, or it no longer verifies. Install it again.",
  OverlayNotAllowed: "An overlay can be pinned only with the national cartridge it requires.",
  NationalCartridgeFixed: "This vault already uses another country's pack. A vault keeps one country.",
  NoPinSet: "No pack is pinned in this vault yet. Pin one on the Packs and rates screen first.",
  NoIdentifierCheck: "No pinned pack checks tax identifiers. Nothing was checked.",
  NoRuleInForce: "No rule version is in force on this date. Nothing was substituted: the rule has not started yet, or it has been withdrawn.",
  ConfigurationInvalid: "The cartridge does not accept this setting (its reason is in brackets).",
  LongYearExceptionNotAllowed: "The pinned pack's ledger policy does not list this kind of longer year.",
  FinancingMix: "The financing mix must add up to 100.00% (it adds up to the percent in brackets).",
  BridgeUnbalanced: "The bridge does not add up to the movement, so it is not shown.",
  RangeOutOfOrder: "The lower end of the range must not be above the upper end.",
  QuartilesOutOfOrder: "The lower quartile must not be above the median, nor the median above the upper quartile (the ratio in brackets).",
  FileExists: "A file already exists at this path. Choose a path that is free; nothing was written.",
  FileUnwritable: "The file could not be written there. Nothing was recorded and no part of the file was left behind.",
  SealMismatch: "The file does not match its seal: it was changed after it was sealed. Nothing was received.",
  AlreadyReceived: "This sealed file was received already. Its draft is in the Received list.",
  OwnSeal: "This book sealed this file itself. A book does not receive its own sealed file.",
  SealUnknown: "The acknowledgement is for a seal this book did not send.",
  AlreadyAcknowledged: "This seal is acknowledged already.",
  PeriodMismatch: "A return's period end is not the consolidation's period end.",
};

export function messageFor(code: string): string {
  return MESSAGES[code] ?? "The command was refused.";
}

// Today's local date as YYYY-MM-DD: the en-CA format is the ISO form.
export function today(): string {
  return new Date().toLocaleDateString("en-CA");
}
