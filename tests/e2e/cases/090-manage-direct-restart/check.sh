#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

expect test -s "$W/before.json"
expect cmp -s "$W/before.json" "$W/failed.json"
grep_in '^[0-9][0-9]*$' "$W/before.pid"
expect cmp -s "$W/before.pid" "$W/failed.pid"
grep_in '"version"' "$W/version.json"
expect test -s "$W/retry.pid"
refuse cmp -s "$W/before.pid" "$W/retry.pid"
expect_no_core
refuse test -e "$W/xdg/runtime/mihomo-tui/direct/process.json"

exit $((fail > 0))
