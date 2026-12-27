import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import type { ScreenProps } from "./App";
import { send } from "./channel";
import type { ConfigKeyView } from "./generated/ConfigKeyView";
import type { NewVaultSession } from "./generated/NewVaultSession";
import type { PackView } from "./generated/PackView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";
import { setOpenPath, setSession } from "./session";

// The currencies the kernel compiles (the codes of S00). The kernel refuses
// any other with UnknownCurrency.
const CURRENCIES = ["GBP", "USD", "EUR", "AED", "INR", "BDT", "JPY", "KWD", "BHD", "CLF", "UYW"];

// The Create vault screen: the path, the name, the base currency, the
// Owner's name, the cartridge with the questions its pack asks, the two setup
// questions and the passphrase. When the vault
// is made, the recovery key is shown once with the warning that losing every
// key loses the books, and the vault is entered only after the person
// confirms that it is written down.
export function CreateVaultScreen({ active, titleId }: ScreenProps) {
  const [path, setPath] = useState("");
  const [name, setName] = useState("");
  const [currency, setCurrency] = useState("GBP");
  const [ownerName, setOwnerName] = useState("");
  const [multiCountry, setMultiCountry] = useState(false);
  const [multiCurrency, setMultiCurrency] = useState(false);
  const [passphrase, setPassphrase] = useState("");
  const [confirmation, setConfirmation] = useState("");
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [busy, setBusy] = useState(false);
  const [created, setCreated] = useState<NewVaultSession | undefined>(undefined);
  const [written, setWritten] = useState(false);
  const inFlight = useRef(false);
  // "" is a vault with no cartridge; otherwise the id of an installed cartridge, whose latest
  // pack the vault pins at creation.
  const [cartridge, setCartridge] = useState("");
  const [packs, setPacks] = useState<PackView[]>([]);

  // The installed packs are offered each time the screen is shown: installing one needs no vault.
  useEffect(() => {
    if (active) {
      void send({ command: "list_packs", args: {} }, "pack_list").then((reply) => {
        if (reply.ok) {
          setPacks(reply.value);
        }
      });
    }
  }, [active]);
  // A vault is created with a national cartridge; the other kinds are pinned beside it later.
  const cartridges = [...new Set(packs.filter((pack) => pack.kind === "national").map((pack) => pack.cartridge_id))].sort();

  // The keys the chosen cartridge's pack declares, and the answers given so far, by key.
  const [questions, setQuestions] = useState<ConfigKeyView[]>([]);
  const [answers, setAnswers] = useState<Record<string, string>>({});
  // The kernel creates the vault from the cartridge's latest installed pack, so the questions are that pack's.
  const latestVersion = packs
    .filter((pack) => pack.cartridge_id === cartridge)
    .reduce<number | undefined>((best, pack) => (best === undefined || pack.pack_version > best ? pack.pack_version : best), undefined);
  useEffect(() => {
    // The answers go with the list: another cartridge, or a newer pack of the same one, starts unanswered.
    setQuestions([]);
    setAnswers({});
    if (latestVersion === undefined) {
      return;
    }
    // A reply for a cartridge that is no longer the chosen one is dropped.
    let chosen = true;
    void send({ command: "pack_info", args: { cartridge_id: cartridge, pack_version: latestVersion } }, "pack_info").then((reply) => {
      if (!chosen) {
        return;
      }
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setQuestions(reply.value.configuration);
    });
    return () => {
      chosen = false;
    };
  }, [cartridge, latestVersion]);

  const refuse = (code: string, detail?: string) => setNotice({ kind: "refused", code, detail });

  const onSubmit = async (event: FormEvent) => {
    event.preventDefault();
    if (inFlight.current) {
      return;
    }
    if (path.trim() === "" || name.trim() === "" || ownerName.trim() === "") {
      refuse("FieldsMissing");
      return;
    }
    if (passphrase === "") {
      refuse("PassphraseEmpty");
      return;
    }
    if (passphrase !== confirmation) {
      refuse("PassphraseMismatch");
      return;
    }
    inFlight.current = true;
    setBusy(true);
    const reply = await send(
      {
        command: "create_vault",
        args: {
          path: path.trim(),
          name: name.trim(),
          base_currency: currency,
          owner_name: ownerName.trim(),
          setup_answers: { multi_country: multiCountry, multi_currency: multiCurrency },
          passphrase,
          cartridge_id: cartridge === "" ? null : cartridge,
          // Only an answer that differs from the pack's default is sent: the cartridge reads the default for the rest.
          cartridge_settings: Object.fromEntries(
            questions.flatMap((question) => {
              const answer = answers[question.key];
              return answer === undefined || answer === question.default ? [] : [[question.key, answer]];
            }),
          ),
        },
      },
      "new_vault_session",
    );
    inFlight.current = false;
    setBusy(false);
    if (!reply.ok) {
      refuse(reply.code, reply.detail);
      return;
    }
    // The passphrase leaves the window's state as soon as the vault exists.
    setPassphrase("");
    setConfirmation("");
    setNotice({ kind: "done", text: `The vault ${name.trim()} is created.` });
    setCreated(reply.value);
    setWritten(false);
    // The warning takes focus so that a screen reader reads it first.
    setTimeout(() => document.getElementById("recovery-warning")?.focus(), 0);
  };

  const enter = () => {
    if (created !== undefined) {
      setOpenPath(path.trim());
      setSession(created.session);
      setCreated(undefined);
    }
  };

  return (
    <main className="screen" hidden={!active}>
      <h1 id={titleId} tabIndex={-1}>
        Create vault
      </h1>
      <p className="summary">
        A vault is one encrypted folder that holds one set of books. Choose a folder on this computer that no sync
        service watches.
      </p>
      <Notices notice={notice} />

      {created === undefined && (
        <form className="panel" onSubmit={(event) => void onSubmit(event)} aria-label="New vault">
          <div className="fields">
            <label>
              Vault folder, ending in .aurion
              <input
                value={path}
                onChange={(event) => setPath(event.target.value)}
                placeholder="/Users/you/Books/MyBooks.aurion"
                autoComplete="off"
              />
            </label>
            <label>
              Name of the books
              <input value={name} onChange={(event) => setName(event.target.value)} autoComplete="off" />
            </label>
            <label>
              Base currency
              <select value={currency} onChange={(event) => setCurrency(event.target.value)}>
                {CURRENCIES.map((code) => (
                  <option key={code} value={code}>
                    {code}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Your name, as the Owner
              <input value={ownerName} onChange={(event) => setOwnerName(event.target.value)} autoComplete="off" />
            </label>
            <label>
              Cartridge (the country rules)
              <select id="cartridge" value={cartridge} onChange={(event) => setCartridge(event.target.value)}>
                <option value="">None: a plain set of books</option>
                {cartridges.map((id) => (
                  <option key={id} value={id}>
                    {id}
                  </option>
                ))}
              </select>
            </label>
            <p className="summary">
              A cartridge brings its chart of accounts, rates and rules from an installed pack. Install a pack on the
              Packs and rates screen first (Alt+N).
            </p>
          </div>
          {questions.length > 0 && (
            <fieldset>
              <legend>Cartridge settings</legend>
              <div className="fields">
                {questions.map((question) => {
                  const value = answers[question.key] ?? question.default;
                  const answer = (next: string) => setAnswers((current) => ({ ...current, [question.key]: next }));
                  return (
                    <label key={question.key}>
                      {question.key}
                      {question.kind === "text" ? (
                        <input value={value} onChange={(event) => answer(event.target.value)} autoComplete="off" />
                      ) : (
                        <select value={value} onChange={(event) => answer(event.target.value)}>
                          {question.default === "" && <option value="">Choose an answer</option>}
                          {question.kind === "bool" ? (
                            <>
                              <option value="true">Yes</option>
                              <option value="false">No</option>
                            </>
                          ) : (
                            question.choices.map((choice) => (
                              <option key={choice} value={choice}>
                                {choice}
                              </option>
                            ))
                          )}
                        </select>
                      )}
                    </label>
                  );
                })}
                <p className="summary">
                  These are the settings the cartridge&apos;s pack declares, shown by their keys. The cartridge checks the
                  answers before the vault is made, and it makes no vault for a business it does not serve.
                </p>
              </div>
            </fieldset>
          )}
          <fieldset>
            <legend>Two questions</legend>
            <label className="check">
              <input type="checkbox" checked={multiCountry} onChange={(event) => setMultiCountry(event.target.checked)} />
              The books will cover more than one country.
            </label>
            <label className="check">
              <input type="checkbox" checked={multiCurrency} onChange={(event) => setMultiCurrency(event.target.checked)} />
              The books will use more than one currency.
            </label>
            <p className="summary">
              AURION works in single mode for now. A yes is recorded, and the vault is created in single mode.
            </p>
          </fieldset>
          <div className="fields">
            <label>
              Passphrase
              <input type="password" value={passphrase} onChange={(event) => setPassphrase(event.target.value)} autoComplete="new-password" />
            </label>
            <label>
              Passphrase again
              <input
                type="password"
                value={confirmation}
                onChange={(event) => setConfirmation(event.target.value)}
                autoComplete="new-password"
              />
            </label>
          </div>
          <div className="actions">
            <button type="submit" className="primary" disabled={busy}>
              Create vault <kbd>Enter</kbd>
            </button>
          </div>
        </form>
      )}

      {created !== undefined && (
        <section className="panel" aria-labelledby="recovery-warning">
          <h2 id="recovery-warning" tabIndex={-1}>
            Write down the recovery key
          </h2>
          <p className="warning">
            This recovery key is shown once and kept nowhere. If you lose the passphrase and this key, nobody can open the
            books again, AURION included. Write it down and keep it apart from this computer.
          </p>
          <p className="recovery-key" aria-label="Recovery key">
            {created.recovery_key}
          </p>
          <label className="check">
            <input type="checkbox" checked={written} onChange={(event) => setWritten(event.target.checked)} />I have written the recovery key down.
          </label>
          <div className="actions">
            <button type="button" className="primary" disabled={!written} onClick={enter}>
              Continue to the books
            </button>
          </div>
        </section>
      )}
    </main>
  );
}
