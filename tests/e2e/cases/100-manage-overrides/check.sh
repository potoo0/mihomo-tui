#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

expect_no_core
grep_in 'log-level: warning' "$W/mihomo/config.yaml"
grep_in '"log-level"[[:space:]]*:[[:space:]]*"warning"' "$W/live.json"
grep_in 'log-level: info' "$W/xdg/data/mihomo-tui/profiles/profile-minimal/source.yaml"
grep_out ' ERROR ' "$W/tui.log"

exit $((fail > 0))
