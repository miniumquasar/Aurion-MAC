import type { CloseReportView } from "./generated/CloseReportView";

// What the person is told after a vault is closed. The kernel releases the vault
// lock in every case; the automatic local snapshot either was written or failed
// with a reason, and a failure changes no data.
export function closeText(report: CloseReportView): string {
  if (report.snapshot_error !== null) {
    return `The vault is closed and its lock is released. The automatic local snapshot failed: ${report.snapshot_error}. No data was changed; make a backup by hand.`;
  }
  return "The vault is closed and its lock is released. An automatic local snapshot was kept.";
}
