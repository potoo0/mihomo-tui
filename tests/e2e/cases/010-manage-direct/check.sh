#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

config=$W/mihomo/config.yaml

# The Core was stopped through the CLI before the tape ended.
expect_no_core
refuse test -e "$W/xdg/runtime/mihomo-tui/direct/process.json"

# The Service row can still show the previous PID during Restart. The CLI waits for the lock.
before=$(grep '"viewport_text"' "$W/before.state.json" | grep -oE 'Running \(PID [0-9]+\)')
after=$(grep -oE 'Running \(PID [0-9]+\)' "$W/status.after")
expect test -n "$before"
expect test -n "$after"
refuse test "$before" = "$after"
refuse curl -s -m 2 -H 'Authorization: Bearer e2e-secret' http://127.0.0.1:19096/version

# The valid profile was written; the rejected one never touched the file.
grep_in 'MATCH,DIRECT' "$config"
grep_out 'not-a-mode' "$config"
grep_out ' ERROR ' "$W/tui.log"

exit $((fail > 0))
