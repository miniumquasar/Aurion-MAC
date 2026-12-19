import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { DrillProps, ScreenProps } from "./App";
import { send } from "./channel";
import type { SearchPostingsView } from "./generated/SearchPostingsView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The Search screen (§28 local search): posted documents whose narrative or
// source reference holds the words, whose reference is the text, or with a
// posting of the amount typed, newest first, a page at a time. Enter on a
// match opens its postings. The kernel pages; the screen keeps the earlier
// pages' starts to go back, and does no arithmetic.
export function SearchScreen({ active, titleId, onDrill }: ScreenProps & DrillProps) {
  const [typed, setTyped] = useState("");
  const [view, setView] = useState<SearchPostingsView | undefined>(undefined);
  // The `skip` of each page before the one shown.
  const [earlier, setEarlier] = useState<number[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  // Counts the requests: a reply that a later request overtook is dropped.
  const asked = useRef(0);

  useEffect(() => {
    if (active && view === undefined) {
      document.getElementById("search-text")?.focus();
    }
  }, [active, view]);

  const load = async (text: string, skip: number | null) => {
    const turn = asked.current + 1;
    asked.current = turn;
    const reply = await send({ command: "search_postings", args: { text, skip } }, "search_postings");
    if (turn !== asked.current) {
      return false;
    }
    if (!reply.ok) {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
      return false;
    }
    setNotice(NO_NOTICE);
    setView(reply.value);
    return true;
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    setEarlier([]);
    void load(typed, null);
  };

  const next = async () => {
    if (view?.next_skip != null && (await load(view.text, view.next_skip))) {
      setEarlier((pages) => [...pages, view.skip]);
    }
  };

  const previous = async () => {
    const back = earlier.at(-1);
    if (view !== undefined && back !== undefined && (await load(view.text, back))) {
      setEarlier((pages) => pages.slice(0, -1));
    }
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Search
        </h1>
        <form className="fields" onSubmit={submit} role="search" aria-label="Search posted documents">
          <label>
            Words, reference or amount
            <input
              id="search-text"
              value={typed}
              onChange={(event) => setTyped(event.target.value)}
              autoComplete="off"
              maxLength={100}
            />
          </label>
          <button type="submit" className="primary">
            Search <kbd>Enter</kbd>
          </button>
        </form>
      </header>
      <p className="summary">Posted documents, newest first. Enter on a match opens its postings.</p>
      <Notices notice={notice} />

      {view !== undefined && (
        <section className="pane" aria-label={`Matches for ${view.text}`}>
          <table aria-label={`Matches for ${view.text}`}>
            <thead>
              <tr>
                <th scope="col">Journal</th>
                <th scope="col">Date</th>
                <th scope="col">Narrative</th>
                <th scope="col">Source reference</th>
                <th scope="col" className="amount">
                  Amount
                </th>
              </tr>
            </thead>
            <tbody>
              {view.hits.length === 0 && (
                <tr>
                  <td colSpan={5}>No posted document matches {view.text}.</td>
                </tr>
              )}
              {view.hits.map((hit) => {
                const open = () =>
                  onDrill({
                    target: { target: "document", value: { document_id: hit.document_id } },
                    title: `Journal ${hit.reference}`,
                    back: "search",
                    backFocusId: `search-row-${hit.document_id}`,
                  });
                return (
                  <tr
                    key={hit.document_id}
                    id={`search-row-${hit.document_id}`}
                    tabIndex={0}
                    className="row-action"
                    onClick={open}
                    onKeyDown={(event) => {
                      if (event.key === "Enter" && event.target === event.currentTarget) {
                        event.preventDefault();
                        open();
                      }
                    }}
                  >
                    <th scope="row">{hit.reference}</th>
                    <td>{hit.date}</td>
                    <td>{hit.narrative}</td>
                    <td>{hit.source_ref ?? ""}</td>
                    <td className="amount">{hit.amount}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
          <div className="pane-foot">
            <div className="actions">
              <button type="button" disabled={earlier.length === 0} onClick={() => void previous()}>
                Newer matches
              </button>
              <button type="button" disabled={view.next_skip == null} onClick={() => void next()}>
                Older matches
              </button>
            </div>
          </div>
        </section>
      )}
    </main>
  );
}
