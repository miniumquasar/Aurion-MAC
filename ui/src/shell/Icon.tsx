import type { ReactNode } from "react";

// One outline set on a 16-unit grid, 1.5 stroke, drawn in the text colour.
// Every icon is decoration beside a word, so it is hidden from a screen reader.

export type Glyph =
  | "clients"
  | "inbox"
  | "record"
  | "comply"
  | "analyse"
  | "plan"
  | "model"
  | "allocate"
  | "control"
  | "start"
  | "search"
  | "chevron"
  | "lock"
  | "sun"
  | "moon"
  | "auto"
  | "rows"
  | "panel"
  | "shield"
  | "person"
  | "clock";

const PATHS: Record<Glyph, ReactNode> = {
  clients: (
    <>
      <rect x="2.5" y="2.5" width="4.5" height="4.5" rx=".8" />
      <rect x="9" y="2.5" width="4.5" height="4.5" rx=".8" />
      <rect x="2.5" y="9" width="4.5" height="4.5" rx=".8" />
      <rect x="9" y="9" width="4.5" height="4.5" rx=".8" />
    </>
  ),
  inbox: (
    <>
      <path d="M2.5 9.5 4 3.5h8l1.5 6" />
      <path d="M2.5 9.5v3h11v-3h-3.2a2.3 2.3 0 0 1-4.6 0Z" />
    </>
  ),
  record: (
    <>
      <path d="M3.5 2.5h7.5a1.5 1.5 0 0 1 1.5 1.5v9.5H5a1.5 1.5 0 0 1-1.5-1.5Z" />
      <path d="M6 5.5h4M6 8h4" />
    </>
  ),
  comply: (
    <>
      <path d="M8 2.2 13 4v4c0 3-2.1 5-5 5.8C5.1 13 3 11 3 8V4Z" />
      <path d="m5.8 8 1.6 1.6L10.4 6.4" />
    </>
  ),
  analyse: (
    <>
      <path d="M2.5 13.5h11" />
      <path d="M4.5 11V8M8 11V4.5M11.5 11V6.5" />
    </>
  ),
  plan: (
    <>
      <path d="M2.5 11.5 6 8l2.5 2 5-5.5" />
      <path d="M10.5 4.5h3v3" />
    </>
  ),
  model: (
    <>
      <path d="M8 2.2 13.2 5v6L8 13.8 2.8 11V5Z" />
      <path d="M2.8 5 8 7.8 13.2 5M8 7.8v6" />
    </>
  ),
  allocate: (
    <>
      <circle cx="8" cy="3.8" r="1.6" />
      <circle cx="3.8" cy="12" r="1.6" />
      <circle cx="12.2" cy="12" r="1.6" />
      <path d="M8 5.4v2.4M8 7.8 4.6 10.6M8 7.8l3.4 2.8" />
    </>
  ),
  control: (
    <>
      <path d="M2.5 4.5h6M11.5 4.5h2M2.5 11.5h2M7.5 11.5h6" />
      <circle cx="10" cy="4.5" r="1.5" />
      <circle cx="6" cy="11.5" r="1.5" />
    </>
  ),
  start: (
    <>
      <path d="M2.5 5.5a1 1 0 0 1 1-1h3l1.2 1.5h4.8a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-9a1 1 0 0 1-1-1Z" />
    </>
  ),
  search: (
    <>
      <circle cx="7" cy="7" r="4" />
      <path d="m10 10 3.2 3.2" />
    </>
  ),
  chevron: <path d="m4.5 6.5 3.5 3.5 3.5-3.5" />,
  lock: (
    <>
      <rect x="3.5" y="7" width="9" height="6.5" rx="1.2" />
      <path d="M5.5 7V5.2a2.5 2.5 0 0 1 5 0V7" />
    </>
  ),
  sun: (
    <>
      <circle cx="8" cy="8" r="2.6" />
      <path d="M8 2v1.4M8 12.6V14M2 8h1.4M12.6 8H14M3.8 3.8l1 1M11.2 11.2l1 1M12.2 3.8l-1 1M4.8 11.2l-1 1" />
    </>
  ),
  moon: <path d="M12.8 9.6A5.2 5.2 0 0 1 6.4 3.2a5.2 5.2 0 1 0 6.4 6.4Z" />,
  auto: (
    <>
      <circle cx="8" cy="8" r="5.3" />
      <path d="M8 2.7v10.6" />
      <path d="M8 4.6a3.4 3.4 0 0 1 0 6.8" />
    </>
  ),
  rows: <path d="M2.5 4h11M2.5 8h11M2.5 12h11" />,
  panel: (
    <>
      <rect x="2.5" y="3" width="11" height="10" rx="1.4" />
      <path d="M6.5 3v10" />
    </>
  ),
  shield: (
    <>
      <path d="M8 2.2 13 4v4c0 3-2.1 5-5 5.8C5.1 13 3 11 3 8V4Z" />
    </>
  ),
  person: (
    <>
      <circle cx="8" cy="5.5" r="2.5" />
      <path d="M3 13.5a5 5 0 0 1 10 0" />
    </>
  ),
  clock: (
    <>
      <circle cx="8" cy="8" r="5.3" />
      <path d="M8 5v3.2l2 1.3" />
    </>
  ),
};

export function Icon({ name, size = "16" }: { name: Glyph; size?: "14" | "16" | "18" }) {
  return (
    <svg
      className="icon"
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.5"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
      focusable="false"
    >
      {PATHS[name]}
    </svg>
  );
}
