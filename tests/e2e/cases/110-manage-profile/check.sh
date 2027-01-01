#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

expect cmp -s "$W/local.yaml" /src/tests/e2e/fixtures/sources/minimal.yaml
grep_in 'log-level: info' "$W/mihomo/config.yaml"
grep_in 'secret: e2e-secret' "$W/mihomo/config.yaml"
grep_in '"name": "Local renamed"' "$W/xdg/data/mihomo-tui/applied.json"
grep_out ' ERROR ' "$W/tui.log"

exit $((fail > 0))
