#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

for action in start stop restart uninstall; do
  grep_in '^1$' "$W/$action.status"
  grep_in "outside this Direct backend's control" "$W/$action.log"
done
expect test "$(pgrep -u tester -x mihomo)" = "$(cat "$W/external.pid")"
expect curl -fsS -m 5 -H 'Authorization: Bearer e2e-secret' http://127.0.0.1:19096/version
expect cmp -s "$W/before.yaml" "$W/mihomo/config.yaml"
refuse test -e "$W/xdg/runtime/mihomo-tui/direct/process.json"
refuse test -e "$W/xdg/data/mihomo-tui/applied.json"

exit $((fail > 0))
