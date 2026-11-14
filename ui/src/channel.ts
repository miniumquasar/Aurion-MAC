import { invoke } from "@tauri-apps/api/core";

import type { CommandArgs } from "./generated/CommandArgs";
import type { CommandResult } from "./generated/CommandResult";

type ResultKind = CommandResult["result"];
type ResultValue<K extends ResultKind> = Extract<CommandResult, { result: K }>["value"];

export type Reply<T> = { ok: true; value: T } | { ok: false; code: string };

// The one call on the command channel. The kernel answers with the variant
// of CommandResult that the command returns, or rejects with a
// CommandFailure; either way the screen receives a Reply and never throws.
export async function send<K extends ResultKind>(
  request: CommandArgs,
  expected: K,
): Promise<Reply<ResultValue<K>>> {
  try {
    const reply = await invoke<CommandResult>("dispatch", { request });
    if (reply.result !== expected) {
      return { ok: false, code: "ShapeInvalid" };
    }
    return { ok: true, value: reply.value as ResultValue<K> };
  } catch (error: unknown) {
    return { ok: false, code: codeOf(error) };
  }
}

function codeOf(error: unknown): string {
  if (typeof error === "object" && error !== null && "code" in error) {
    const { code } = error;
    if (typeof code === "string") {
      return code;
    }
  }
  // Not a CommandFailure: the channel itself did not answer.
  return String(error);
}

const MESSAGES: Record<string, string> = {
  CodeTaken: "Another account already has this code.",
  InvalidFlags:
    "These flags cannot go together: one control kind per account, retained earnings and restricted equity on Equity accounts only, and one active receivables or payables control account.",
  ShapeInvalid:
    "Something is missing or not in its form. Dates are YYYY-MM-DD, every line needs an account, and each line has its amount in Debit or in Credit, not both.",
  Unbalanced: "The debits and the credits do not balance.",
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
  NoSession: "There is no open session; restart AURION.",
  ClockNotSet: "The kernel has no clock; restart AURION.",
  UnknownCommand: "The kernel does not know this command.",
};

export function messageFor(code: string): string {
  return MESSAGES[code] ?? "The command was refused.";
}

// Today's local date as YYYY-MM-DD: the en-CA format is the ISO form.
export function today(): string {
  return new Date().toLocaleDateString("en-CA");
}
