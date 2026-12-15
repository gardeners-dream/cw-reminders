#!/usr/bin/env bash
# Runs a command, and if it fails, repeats the end of its output as a GitHub
# error annotation so the reason is visible on the commit's checks page.
#   bash scripts/ci-run.sh <command> [args...]
log=$(mktemp)
"$@" 2>&1 | tee "$log"
code=${PIPESTATUS[0]}
if [ "$code" -ne 0 ]; then
  tail_text=$(tail -c 6000 "$log" | tr -d '\r' | sed -e 's/\x1b\[[0-9;]*m//g' -e 's/%/%25/g' | sed -e ':a' -e 'N' -e '$!ba' -e 's/\n/%0A/g')
  echo "::error title=Failed: $1 ${2:-}::$tail_text"
fi
exit "$code"
