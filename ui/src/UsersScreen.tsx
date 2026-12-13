import { useCallback, useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import type { Role } from "./generated/Role";
import type { UserRecord } from "./generated/UserRecord";

const ROLES: { value: Role; label: string }[] = [
  { value: "owner", label: "Owner (everything)" },
  { value: "reviewer", label: "Reviewer (posts, locks, closes a year)" },
  { value: "preparer", label: "Preparer (posts)" },
  { value: "viewer", label: "Viewer (reads)" },
];

// The Users screen: who may open this vault and what each may do. Only the Owner adds
// a user, changes a role, disables a user or removes a passphrase slot. A user is
// never deleted. Passphrases are typed into password fields and never shown.
export function UsersScreen({ active, titleId }: ScreenProps) {
  const [users, setUsers] = useState<UserRecord[]>([]);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [name, setName] = useState("");
  const [role, setRole] = useState<Role>("preparer");
  const [passphrase, setPassphrase] = useState("");
  const [ownerPassphrase, setOwnerPassphrase] = useState("");
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [authority, setAuthority] = useState("");
  const [work, setWork] = useState<string[]>(["bookkeeping", "tax_returns"]);
  const [conflict, setConflict] = useState("none");
  const [disposition, setDisposition] = useState("");
  const [twoPerson, setTwoPerson] = useState(false);
  const [reviewer, setReviewer] = useState("");
  const [alternative, setAlternative] = useState("");
  const inFlight = useRef(false);

  const reload = useCallback(async () => {
    const reply = await send({ command: "list_users", args: {} }, "user_list");
    if (reply.ok) {
      setUsers(reply.value);
    } else {
      setNotice({ kind: "refused", code: reply.code });
    }
  }, []);

  useEffect(() => {
    if (active) {
      void reload();
    }
  }, [active, reload]);

  const once = async (work: () => Promise<void>) => {
    if (inFlight.current) {
      return;
    }
    inFlight.current = true;
    try {
      await work();
    } finally {
      inFlight.current = false;
    }
  };

  // E1 (AC27): the engagement, saved as a new version of the vault setting `engagement`.
  const engage = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const optional = (text: string) => (text.trim() === "" ? undefined : text.trim());
      const value = JSON.stringify({
        client_authority: authority.trim(),
        permitted_work: work,
        conflict,
        conflict_disposition: conflict === "resolved" ? optional(disposition) : undefined,
        two_person: twoPerson,
        reviewer: twoPerson ? optional(reviewer) : undefined,
        alternative: twoPerson ? optional(alternative) : undefined,
      });
      const reply = await send({ command: "save_vault_setting", args: { change: { kind: "setting", key: "engagement", value } } }, "master_data_receipt");
      setNotice(reply.ok ? { kind: "done", text: "The engagement was saved as a new version." } : { kind: "refused", code: reply.code, detail: reply.detail });
    });
  };

  const add = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send(
        { command: "add_user", args: { name, role, passphrase, owner_passphrase: ownerPassphrase } },
        "master_data_receipt",
      );
      setPassphrase("");
      setOwnerPassphrase("");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      setNotice({ kind: "done", text: `Added ${name} as ${role}.` });
      setName("");
      await reload();
    });
  };

  const act = (text: string, request: Parameters<typeof send>[0]) =>
    once(async () => {
      const reply = await send(request, "master_data_receipt");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      setNotice({ kind: "done", text });
      await reload();
    });

  const change = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send({ command: "change_passphrase", args: { current, new: next } }, "master_data_receipt");
      setCurrent("");
      setNext("");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code });
        return;
      }
      setNotice({ kind: "done", text: "Your passphrase is changed. Use the new one the next time you open the vault." });
    });
  };

  return (
    <main className="screen screen-wide" hidden={!active}>
      <header className="page-head">
        <h1 id={titleId} tabIndex={-1}>
          Users
        </h1>
      </header>
      <p className="summary">
        Each user opens the vault with their own passphrase. A user is disabled, never deleted. The last Owner
        cannot be disabled, demoted or lose their slot, and the recovery key stays.
      </p>
      <Notices notice={notice} />

      <div className="workbench">
        <section className="pane" aria-labelledby="users-title">
          <div className="pane-body">
            <h2 id="users-title">
              Users <span className="count">{users.length}</span>
            </h2>
            {users.length === 0 ? <p className="pane-empty">No users listed.</p> : null}
          </div>
          {users.length === 0 ? null : (
            <table aria-labelledby="users-title">
              <thead>
                <tr>
                  <th scope="col">Name</th>
                  <th scope="col">Role</th>
                  <th scope="col">State</th>
                  <th scope="col">Passphrase slot</th>
                  <th scope="col">Actions</th>
                </tr>
              </thead>
              <tbody>
                {users.map((user) => (
                  <tr key={user.user_id}>
                    <th scope="row">{user.name}</th>
                    <td>
                      <select
                        aria-label={`Role of ${user.name}`}
                        value={user.role}
                        onChange={(event) =>
                          void act(`${user.name} is now ${event.target.value}.`, {
                            command: "set_role",
                            args: { user_id: user.user_id, role: event.target.value as Role },
                          })
                        }
                      >
                        {ROLES.map((entry) => (
                          <option key={entry.value} value={entry.value}>
                            {entry.value}
                          </option>
                        ))}
                      </select>
                    </td>
                    <td>
                      <span className={user.state === "active" ? "status status-pass" : "status status-pending"}>
                        {user.state === "active" ? "Active" : "Disabled"}
                      </span>
                    </td>
                    <td>{user.slot_id === undefined ? "Removed" : "In the vault"}</td>
                    <td>
                      <button
                        type="button"
                        disabled={user.state === "disabled"}
                        onClick={() =>
                          void act(`${user.name} is disabled.`, { command: "disable_user", args: { user_id: user.user_id } })
                        }
                      >
                        Disable
                      </button>{" "}
                      <button
                        type="button"
                        disabled={user.slot_id === undefined}
                        onClick={() =>
                          void act(`The passphrase slot of ${user.name} is removed.`, {
                            command: "remove_key_slot",
                            args: { user_id: user.user_id },
                          })
                        }
                      >
                        Remove slot
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>

        <aside className="pane pane-detail" aria-label="Add a user and change my passphrase">
          <form className="pane-body" onSubmit={add} aria-labelledby="user-form-title">
            <h2 id="user-form-title">Add a user</h2>
            <div className="fields">
              <label>
                Name
                <input id="user-name" value={name} onChange={(event) => setName(event.target.value)} autoComplete="off" required />
              </label>
              <label>
                Role
                <select value={role} onChange={(event) => setRole(event.target.value as Role)}>
                  {ROLES.map((entry) => (
                    <option key={entry.value} value={entry.value}>
                      {entry.label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Their passphrase
                <input type="password" value={passphrase} onChange={(event) => setPassphrase(event.target.value)} autoComplete="new-password" required />
              </label>
              <label>
                Your passphrase (the Owner's)
                <input type="password" value={ownerPassphrase} onChange={(event) => setOwnerPassphrase(event.target.value)} autoComplete="current-password" required />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Add user
              </button>
            </div>
          </form>

          <form className="pane-foot" onSubmit={change} aria-labelledby="passphrase-title">
            <h2 id="passphrase-title">Change my passphrase</h2>
            <div className="fields">
              <label>
                Current passphrase
                <input type="password" value={current} onChange={(event) => setCurrent(event.target.value)} autoComplete="current-password" required />
              </label>
              <label>
                New passphrase
                <input type="password" value={next} onChange={(event) => setNext(event.target.value)} autoComplete="new-password" required />
              </label>
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Change passphrase
              </button>
            </div>
          </form>

          <form className="pane-foot" onSubmit={engage} aria-labelledby="engagement-title">
            <h2 id="engagement-title">Engagement</h2>
            <p className="summary">
              Tax-return work is held until the client's authority, the permitted work and a conflict check are recorded. Under two
              people, the named reviewer finalises a period someone else prepared.
            </p>
            <div className="fields">
              <label>
                Client authority (who, and how)
                <input value={authority} onChange={(event) => setAuthority(event.target.value)} autoComplete="off" required />
              </label>
              <fieldset>
                <legend>Permitted work</legend>
                {[
                  ["bookkeeping", "Bookkeeping"],
                  ["tax_returns", "Tax returns"],
                  ["year_end", "Year end"],
                ].map(([key, label]) => (
                  <label key={key}>
                    <input
                      type="checkbox"
                      checked={work.includes(key)}
                      onChange={(event) => setWork(event.target.checked ? [...work, key] : work.filter((item) => item !== key))}
                    />
                    {label}
                  </label>
                ))}
              </fieldset>
              <label>
                Conflict check
                <select value={conflict} onChange={(event) => setConflict(event.target.value)}>
                  <option value="none">No conflict</option>
                  <option value="unresolved">Unresolved conflict</option>
                  <option value="resolved">Resolved conflict</option>
                </select>
              </label>
              {conflict === "resolved" && (
                <label>
                  How it was resolved, and by whom
                  <input value={disposition} onChange={(event) => setDisposition(event.target.value)} autoComplete="off" required />
                </label>
              )}
              <label>
                <input type="checkbox" checked={twoPerson} onChange={(event) => setTwoPerson(event.target.checked)} />
                Two people: a named reviewer finalises
              </label>
              {twoPerson && (
                <>
                  <label>
                    Named reviewer
                    <select value={reviewer} onChange={(event) => setReviewer(event.target.value)} required>
                      <option value="">Choose a user</option>
                      {users
                        .filter((user) => user.state === "active" && (user.role === "reviewer" || user.role === "owner"))
                        .map((user) => (
                          <option key={user.user_id} value={user.name}>
                            {user.name}
                          </option>
                        ))}
                    </select>
                  </label>
                  <label>
                    Approved alternative for a small team (optional)
                    <input value={alternative} onChange={(event) => setAlternative(event.target.value)} autoComplete="off" />
                  </label>
                </>
              )}
            </div>
            <div className="actions">
              <button type="submit" className="primary">
                Save engagement
              </button>
            </div>
          </form>
        </aside>
      </div>
    </main>
  );
}
