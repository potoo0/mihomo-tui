#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

expect_no_core
refuse curl -s -m 2 --unix-socket "$W/run/mihomo.sock" http://localhost/version
grep_in 'external-controller-unix' "$W/mihomo/config.yaml"
grep_in '"log-level"[[:space:]]*:[[:space:]]*"warning"' "$W/live.json"
grep_out ' ERROR ' "$W/tui.log"

exit $((fail > 0))
