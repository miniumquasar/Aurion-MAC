import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { SaveTrackingRequest } from "./generated/SaveTrackingRequest";
import type { TrackingCategoryRecord } from "./generated/TrackingCategoryRecord";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The Tracking screen: categories (such as Region) and their values (North, South). A
// name can be changed and an entry can be archived or made active again; nothing is
// deleted, and every change keeps the earlier version. Only active values can be put on a
// line, in the Batch coding grid.
export function TrackingScreen({ active, titleId }: ScreenProps) {
  const [categories, setCategories] = useState<TrackingCategoryRecord[]>([]);
  const [newCategory, setNewCategory] = useState("");
  const [valueCategory, setValueCategory] = useState("");
  const [newValue, setNewValue] = useState("");
  const [edits, setEdits] = useState<Record<string, string>>({});
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_tracking", args: {} }, "tracking_list");
    if (reply.ok) {
      setCategories(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const save = async (request: SaveTrackingRequest, done: string, focusId?: string) => {
    if (inFlight.current) {
      return false;
    }
    inFlight.current = true;
    setBusy(true);
    try {
      const reply = await send({ command: "save_tracking", args: request }, "master_data_receipt");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return false;
      }
      setNotice({ kind: "done", text: done });
      await reload();
      if (focusId !== undefined) {
        document.getElementById(focusId)?.focus();
      }
      return true;
    } finally {
      inFlight.current = false;
      setBusy(false);
    }
  };

  const addCategory = (event: FormEvent) => {
    event.preventDefault();
    const name = newCategory.trim();
    if (name === "") {
      setNotice({ kind: "refused", code: "FieldsMissing" });
      return;
    }
    void save({ kind: "category", name, active: true }, `Added the category ${name}.`, "tracking-new-category").then((ok) => {
      if (ok) {
        setNewCategory("");
      }
    });
  };

  const addValue = (event: FormEvent) => {
    event.preventDefault();
    const name = newValue.trim();
    if (name === "" || valueCategory === "") {
      setNotice({ kind: "refused", code: "FieldsMissing" });
      return;
    }
    void save({ kind: "value", category_id: valueCategory, name, active: true }, `Added the value ${name}.`, "tracking-new-value").then((ok) => {
      if (ok) {
        setNewValue("");
      }
    });
  };

  const nameOf = (id: string, current: string) => (edits[id] ?? current).trim();

  const rename = (request: SaveTrackingRequest, id: string, focusId: string) => {
    void save(request, `Saved ${request.name}.`, focusId).then((ok) => {
      if (ok) {
        setEdits((current) => {
          const next = { ...current };
          delete next[id];
          return next;
        });
      }
    });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Tracking
        </h1>
        <span className="status status-pending">
          {categories.length} {categories.length === 1 ? "category" : "categories"}
        </span>
      </header>
      <p className="summary">
        Tracking categories and values mark posting lines, for example Region: North, South. A name can be changed, and an
        entry can be archived and made active again. Nothing is deleted.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
      <section className="pane" aria-labelledby="tracking-list-title">
      <h2 id="tracking-list-title" className="visually-hidden">
        Categories and values
      </h2>
      {categories.length === 0 ? (
        <p className="pane-empty">No tracking category exists yet.</p>
      ) : (
        <table aria-labelledby="tracking-list-title">
          <thead>
            <tr>
              <th scope="col">Name</th>
              <th scope="col">Kind</th>
              <th scope="col">State</th>
              <th scope="col">Change</th>
            </tr>
          </thead>
          <tbody>
            {categories.flatMap((category) => [
              <tr key={category.category_id}>
                <th scope="row">
                  <input
                    id={`tracking-name-${category.category_id}`}
                    aria-label={`Name of category ${category.name}`}
                    value={edits[category.category_id] ?? category.name}
                    onChange={(event) => setEdits({ ...edits, [category.category_id]: event.target.value })}
                    autoComplete="off"
                  />
                </th>
                <td>Category</td>
                <td>{category.active ? "Active" : "Archived"}</td>
                <td>
                  <button
                    type="button"
                    disabled={busy || nameOf(category.category_id, category.name) === ""}
                    onClick={() =>
                      rename(
                        { kind: "category", category_id: category.category_id, name: nameOf(category.category_id, category.name), active: category.active },
                        category.category_id,
                        `tracking-name-${category.category_id}`,
                      )
                    }
                  >
                    Save name
                  </button>{" "}
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() =>
                      void save(
                        { kind: "category", category_id: category.category_id, name: category.name, active: !category.active },
                        category.active ? `Archived ${category.name}.` : `${category.name} is active again.`,
                        `tracking-name-${category.category_id}`,
                      )
                    }
                  >
                    {category.active ? "Archive" : "Make active"}
                  </button>
                </td>
              </tr>,
              ...category.values.map((value) => (
                <tr key={value.value_id}>
                  <th scope="row">
                    <input
                      id={`tracking-name-${value.value_id}`}
                      aria-label={`Name of value ${value.name} in ${category.name}`}
                      value={edits[value.value_id] ?? value.name}
                      onChange={(event) => setEdits({ ...edits, [value.value_id]: event.target.value })}
                      autoComplete="off"
                    />
                  </th>
                  <td>Value in {category.name}</td>
                  <td>{value.active ? "Active" : "Archived"}</td>
                  <td>
                    <button
                      type="button"
                      disabled={busy || nameOf(value.value_id, value.name) === ""}
                      onClick={() =>
                        rename(
                          {
                            kind: "value",
                            value_id: value.value_id,
                            category_id: category.category_id,
                            name: nameOf(value.value_id, value.name),
                            active: value.active,
                          },
                          value.value_id,
                          `tracking-name-${value.value_id}`,
                        )
                      }
                    >
                      Save name
                    </button>{" "}
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() =>
                        void save(
                          { kind: "value", value_id: value.value_id, category_id: category.category_id, name: value.name, active: !value.active },
                          value.active ? `Archived ${value.name}.` : `${value.name} is active again.`,
                          `tracking-name-${value.value_id}`,
                        )
                      }
                    >
                      {value.active ? "Archive" : "Make active"}
                    </button>
                  </td>
                </tr>
              )),
            ])}
          </tbody>
        </table>
      )}
      </section>

      <aside className="pane pane-detail" aria-label="Add a category or a value">
        <form className="pane-body" onSubmit={addCategory} aria-labelledby="tracking-category-title">
          <h2 id="tracking-category-title">New category</h2>
          <div className="fields">
            <label>
              Name
              <input id="tracking-new-category" value={newCategory} onChange={(event) => setNewCategory(event.target.value)} autoComplete="off" required />
            </label>
          </div>
          <div className="actions">
            <button type="submit" className="primary" disabled={busy}>
              Add category <kbd>Enter</kbd>
            </button>
          </div>
        </form>
        <form className="pane-foot" onSubmit={addValue} aria-labelledby="tracking-value-title">
          <h2 id="tracking-value-title">New value</h2>
          <div className="fields">
            <label>
              Category
              <select value={valueCategory} onChange={(event) => setValueCategory(event.target.value)} required>
                <option value="">Choose a category</option>
                {categories
                  .filter((category) => category.active)
                  .map((category) => (
                    <option key={category.category_id} value={category.category_id}>
                      {category.name}
                    </option>
                  ))}
              </select>
            </label>
            <label>
              Name
              <input id="tracking-new-value" value={newValue} onChange={(event) => setNewValue(event.target.value)} autoComplete="off" required />
            </label>
          </div>
          <div className="actions">
            <button type="submit" className="primary" disabled={busy}>
              Add value <kbd>Enter</kbd>
            </button>
          </div>
        </form>
      </aside>
      </div>
    </main>
  );
}
