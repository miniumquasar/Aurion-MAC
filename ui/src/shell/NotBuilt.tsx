import type { Place } from "./nav";

// The page of a module the kernel has no engine for. It names what the
// module will cover and shows no figure: a number on this page would be a
// number nothing calculated.
export function NotBuilt({ place, titleId }: { place: Place; titleId: string }) {
  return (
    <main className="screen">
      <p className="breadcrumb">{place.stage.label}</p>
      <h1 id={titleId} tabIndex={-1}>
        {place.module.label}
      </h1>
      <section className="panel not-built" aria-label="Not built yet">
        <p className="chip chip-outline">Not built yet</p>
        <p className="not-built-covers">{place.module.covers ?? "This module has no engine in the kernel yet."}</p>
        <p className="summary">
          Nothing here reads the books yet, so this page shows no figures. It will switch on when its calculation is
          built into the kernel and passes the same checks as the rest of the ledger.
        </p>
      </section>
    </main>
  );
}
