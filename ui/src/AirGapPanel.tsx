import { useEffect, useRef, useState } from "react";
import type { FormEvent } from "react";

import { send } from "./channel";
import type { AirGapStateView } from "./generated/AirGapStateView";
import type { AllowListView } from "./generated/AllowListView";
import { NO_NOTICE, Notices } from "./Notices";
import type { Notice } from "./Notices";

// The air-gap state of this installation, in words, with the features that need the network and
// the reason one is off. Switching it Off, and listing a remote destination for a feature, are the
// Owner's acts; anyone else gets the refusal the kernel gives. It reads On when its setting cannot
// be read.
export function AirGapPanel() {
  const [state, setState] = useState<AirGapStateView | undefined>(undefined);
  const [list, setList] = useState<AllowListView | undefined>(undefined);
  const [notice, setNotice] = useState<Notice>(NO_NOTICE);
  const [host, setHost] = useState("");
  const [port, setPort] = useState(443);
  const [feature, setFeature] = useState("");
  const [modelOn, setModelOn] = useState(false);
  const [modelPort, setModelPort] = useState(50051);
  const inFlight = useRef(false);

  const reload = async () => {
    const [stateReply, listReply] = await Promise.all([
      send({ command: "air_gap_state", args: {} }, "air_gap"),
      send({ command: "allow_list", args: {} }, "egress"),
    ]);
    if (stateReply.ok) {
      setState(stateReply.value);
    }
    if (listReply.ok) {
      setList(listReply.value);
    }
  };

  useEffect(() => {
    void reload();
  }, []);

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

  const switchTo = (on: boolean) => {
    void once(async () => {
      const reply = await send({ command: "set_air_gap", args: { on } }, "air_gap");
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setState(reply.value);
      setNotice({ kind: "done", text: on ? "The air-gap is On." : "The air-gap is Off." });
    });
  };

  const addDestination = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send(
        { command: "add_destination", args: { host: host.trim(), port, feature: feature.trim() } },
        "egress",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setList(reply.value);
      setHost("");
      setFeature("");
      setNotice({ kind: "done", text: "The destination is on the allow-list for that feature." });
    });
  };

  const saveModel = (event: FormEvent) => {
    event.preventDefault();
    void once(async () => {
      const reply = await send(
        {
          command: "save_vault_setting",
          args: {
            change: {
              kind: "later_feature",
              feature: "local_model",
              enabled: modelOn,
              port: modelOn ? modelPort : null,
            },
          },
        },
        "master_data_receipt",
      );
      if (!reply.ok) {
        setNotice({ kind: "refused", code: reply.code, detail: reply.detail });
        return;
      }
      setNotice({
        kind: "done",
        text: modelOn ? `The local model is on for this vault, port ${modelPort}.` : "The local model is off for this vault.",
      });
    });
  };

  return (
    <section className="panel" aria-labelledby="airgap-title">
      <h2 id="airgap-title">Air-gap</h2>
      <p>
        {state === undefined
          ? "Reading the air-gap state."
          : state.on
            ? "The air-gap is On: nothing leaves this machine."
            : "The air-gap is Off: only a listed destination, or the local model on its set port, can be reached."}
      </p>
      <p>
        <button type="button" onClick={() => switchTo(false)} disabled={state !== undefined && !state.on}>
          Switch the air-gap Off
        </button>{" "}
        <button type="button" onClick={() => switchTo(true)} disabled={state?.on === true}>
          Switch the air-gap On
        </button>
      </p>
      <h3>Features</h3>
      <ul>
        {(state?.features ?? []).map((item) => (
          <li key={item.feature}>
            {item.feature}: {item.tag}, {item.available ? "available" : "off"}
            {item.reason === null ? "" : `. ${item.reason}`}
          </li>
        ))}
      </ul>
      <h3>Local model</h3>
      <p>
        The local model is a separate process you start yourself; the app only connects to it on this machine, on the port below,
        and only while the air-gap is Off. The app cannot check that the process itself has no network access.
      </p>
      <form onSubmit={saveModel} aria-label="Local model for this vault">
        <label>
          <input type="checkbox" checked={modelOn} onChange={(event) => setModelOn(event.target.checked)} /> Use the local model
          in this vault
        </label>{" "}
        <label>
          Port{" "}
          <input
            type="number"
            min={1}
            max={65535}
            value={modelPort}
            disabled={!modelOn}
            onChange={(event) => setModelPort(event.target.valueAsNumber)}
          />
        </label>{" "}
        <button type="submit">Save</button>
      </form>
      <h3>Allowed destinations</h3>
      {list === undefined || list.entries.length === 0 ? (
        <p>None. The list is empty until the Owner adds a destination for a named feature.</p>
      ) : (
        <ul>
          {list.entries.map((entry) => (
            <li key={`${entry.host}:${entry.port}`}>
              {entry.host}:{entry.port} for {entry.feature}
            </li>
          ))}
        </ul>
      )}
      <form onSubmit={addDestination} aria-label="Add an allowed destination">
        <label>
          Host <input value={host} onChange={(event) => setHost(event.target.value)} required />
        </label>{" "}
        <label>
          Port <input type="number" min={1} max={65535} value={port} onChange={(event) => setPort(event.target.valueAsNumber)} required />
        </label>{" "}
        <label>
          Feature <input value={feature} onChange={(event) => setFeature(event.target.value)} required />
        </label>{" "}
        <button type="submit">Add destination</button>
      </form>
      <Notices notice={notice} />
    </section>
  );
}
