#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

expect_no_core
refuse curl -s -m 2 -H 'Authorization: Bearer e2e-secret' http://127.0.0.1:19096/version
grep_in 'MATCH,DIRECT' "$W/etc/config.yaml"
grep_in '"log-level"[[:space:]]*:[[:space:]]*"warning"' "$W/live.json"
grep_out ' ERROR ' "$W/tui.log"
grep_in '/usr/local/bin/mihomo' "$W/xdg/data/mihomo-tui/direct/trusted.json"

exit $((fail > 0))
