import type { Colour } from "./generated/Colour";

// What each provenance colour says, in words: the colour is also text, never colour alone.
const MEANING: Record<Colour, string> = {
  purple: "Purple, written by a person",
  green: "Green, a person accepted a proposal as it was",
  amber: "Amber, a person accepted a proposal after editing it",
};

export function colourText(colour: Colour): string {
  return MEANING[colour];
}
