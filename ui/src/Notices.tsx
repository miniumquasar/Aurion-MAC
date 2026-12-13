import { useRef } from "react";

import { messageFor } from "./channel";

export type Notice = { kind: "none" } | { kind: "done"; text: string } | { kind: "refused"; code: string; detail?: string };

export const NO_NOTICE: Notice = { kind: "none" };

// Both live regions stay in the page, empty when there is nothing to say,
// so that a screen reader announces each new confirmation or refusal.
// Every setNotice makes a new object; each new object gets a new key, so
// the text node is replaced and a repeat of the same words is announced
// again, where an unchanged text node would stay silent.
export function Notices({ notice }: { notice: Notice }) {
  const last = useRef<{ notice: Notice; count: number }>({ notice, count: 0 });
  if (last.current.notice !== notice) {
    last.current = { notice, count: last.current.count + 1 };
  }
  const key = `notice-${last.current.count}`;
  return (
    <div className="notices">
      <p role="status" className="notice notice-done">
        {notice.kind === "done" ? <span key={key}>{notice.text}</span> : ""}
      </p>
      <p role="alert" className="notice notice-refused">
        {notice.kind === "refused" ? (
          <span key={key}>
            {`${notice.code}: ${messageFor(notice.code)}`}
            {notice.detail !== undefined && notice.detail !== "" && notice.detail !== notice.code ? ` (${notice.detail})` : ""}
          </span>
        ) : (
          ""
        )}
      </p>
    </div>
  );
}
