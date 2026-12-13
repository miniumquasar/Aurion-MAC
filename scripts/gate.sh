#!/bin/sh
# The standing gate on this Mac, quietly: one PASS/FAIL line per step, the full output of
# each step in target/gate-logs/<step>.log, and the last lines of a failing step only.
#
#   sh scripts/gate.sh                 UI build, UI money check, clippy, check-all
#   sh scripts/gate.sh opening vault   the same, then the workspace tests matching each filter
#   sh scripts/gate.sh full            the same, then every workspace test
set -u
cd "$(dirname "$0")/.." || exit 2
logs=target/gate-logs
mkdir -p "$logs"
failed=0

step() {
  name=$1
  shift
  started=$(date +%s)
  if "$@" >"$logs/$name.log" 2>&1; then
    echo "PASS $name ($(($(date +%s) - started))s)"
  else
    echo "FAIL $name ($(($(date +%s) - started))s) - $logs/$name.log"
    tail -n 20 "$logs/$name.log"
    failed=1
  fi
}

step ui-build sh -c 'cd ui && npm run build'
step ui-money cargo xtask check-ui-money
step clippy cargo clippy --all-targets -- -D warnings
step check-all cargo xtask check-all

if [ "${1:-}" = full ]; then
  step tests cargo test --workspace
else
  for filter in "$@"; do
    step "tests-$filter" cargo test --workspace "$filter"
  done
fi

[ "$failed" = 0 ] && echo "GATE PASS" || echo "GATE FAIL"
exit "$failed"
