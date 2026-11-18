import { useSyncExternalStore } from "react";

import type { RestoreResult } from "./generated/RestoreResult";
import type { SessionView } from "./generated/SessionView";

// What the window knows about the vault it works in: the session the kernel
// returned (the only thing sent with each call), the restore waiting to be
// accepted, and the path the Open vault screen offers. The UI holds no
// accounting state; this is only the handle to the kernel's session.
export type AppState = {
  session: SessionView | undefined;
  pendingRestore: RestoreResult | undefined;
  openPath: string;
};

let state: AppState = { session: undefined, pendingRestore: undefined, openPath: "" };
const listeners = new Set<() => void>();

function change(next: Partial<AppState>) {
  state = { ...state, ...next };
  listeners.forEach((listener) => listener());
}

export function setSession(session: SessionView | undefined) {
  change({ session });
}

export function setPendingRestore(pendingRestore: RestoreResult | undefined) {
  change({ pendingRestore });
}

export function setOpenPath(openPath: string) {
  change({ openPath });
}

// The session id every call on the channel carries.
export function currentSessionId(): string | undefined {
  return state.session?.session_id;
}

export function useAppState(): AppState {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => state,
  );
}
