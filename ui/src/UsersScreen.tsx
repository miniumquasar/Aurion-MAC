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
        </aside>
      </div>
    </main>
  );
}
