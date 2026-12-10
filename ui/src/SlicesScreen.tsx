import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ManagementSliceRecord } from "./generated/ManagementSliceRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The Management slices screen: named date ranges for management reports, such as a
// quarter or a project. A slice never feeds a statutory report: the kernel keeps its
// id and a statutory period's id apart.
export function SlicesScreen({ active, titleId }: ScreenProps) {
  const [slices, setSlices] = useState<ManagementSliceRecord[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [name, setName] = useState("");
  const [start, setStart] = useState("");
  const [end, setEnd] = useState("");
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_management_slices", args: {} }, "management_slice_list");
    if (reply.ok) {
      setSlices(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const define = (event: FormEvent) => {
    event.preventDefault();
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    void (async () => {
      try {
        const reply = await send({ command: "define_management_slice", args: { name, start, end } }, "created");
        if (!reply.ok) {
          setNotice({ kind: "refused", code: reply.code });
          return;
        }
        setNotice({ kind: "done", text: `Defined the slice ${name}, ${start} to ${end}.` });
        setName("");
        setStart("");
        setEnd("");
        await reload();
      } finally {
        inFlight.current = false;
      }
    })();
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Management slices
        </h1>
      </header>
      <p className="summary">
        A management slice is a named range of dates for a management report. It is not a statutory period and no
        statutory report reads it.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-labelledby="slices-title">
          <div className="pane-body">
            <h2 id="slices-title">
              Slices <span className="count">{slices.length}</span>
            </h2>
            {slices.length === 0 ? <p className="pane-empty">No management slice yet.</p> : null}
          </div>
          {slices.length === 0 ? null : (
            <table aria-labelledby="slices-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">First day</th>
                  <th scope="col">Last day</th>
                </tr>
              </thead>
              <tbody>
                {slices.map((slice) => (
                  <tr key={slice.management_slice_id}>
                    <th scope="row">{slice.name}</th>
                    <td>{slice.start}</td>
                    <td>{slice.end}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="Define a management slice">
          <form className="pane-body" onSubmit={define} aria-labelledby="slice-form-title">
            <h2 id="slice-form-title">New management slice</h2>
            <div className="fields">
              <label>
                Name
                <input id="slice-name" value={name} onChange={(event) => setName(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                First day
                <input value={start} onChange={(event) => setStart(event.target.value)} autoComplete="off" placeholder="2030-01-01" required />
              </label>
              <label>
                Last day
                <input value={end} onChange={(event) => setEnd(event.target.value)} autoComplete="off" placeholder="2030-03-31" required />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Define slice
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
