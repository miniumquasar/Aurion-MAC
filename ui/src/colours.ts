import type { Colour } from "./generated/Colour";
import type { Condition } from "./generated/Condition";

// What each provenance colour says, in words: the colour is also text, never colour alone.
const MEANING: Record<Colour, string> = {
  purple: "Purple, written by a person",
  green: "Green, a person accepted a proposal as it was",
  amber: "Amber, a person accepted a proposal after editing it",
  blue: "Blue, a person released a rule's proposal as it was, every guardrail clear",
};

export function colourText(colour: Colour): string {
  return MEANING[colour];
}

// Why a proposal is not Blue, one condition at a time.
const WHY: Record<Condition, string> = {
  rule_history: "the rule needs two earlier approvals of the same coding and none later that differs",
  known_contact: "the contact is new",
  tax_treatment: "the tax code, its rules or the contact changed since the last approval",
  amount: "the amount is outside the range of the earlier approvals",
  period: "the period is locked",
  no_duplicate: "it duplicates a document already posted",
  document_type: "it is not a bank spend or a bank receipt",
};

export function whyNotBlue(failed: Condition[]): string {
  return failed.map((condition) => WHY[condition]).join("; ");
}
