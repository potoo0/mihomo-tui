#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

expect_no_core
grep_in '^130$' "$W/cancel.status"
expect test -e "$W/kept-trust"
expect test -e "$W/kept-core"
refuse test -e "$W/xdg/runtime/mihomo-tui/direct/process.json"
refuse test -e "$W/xdg/data/mihomo-tui"
refuse test -e /home/tester/.local/bin/mihomo
for path in mihomo tui.yaml tui.runtime.yaml tui.log local-tui; do
  refuse test -e "$W/$path"
done
expect test -f "$W/sources/minimal.yaml"
exit $((fail > 0))
