#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

expect test -e /etc/systemd/system/mihomo-tui-e2e.service
grep_in '^130$' "$W/cancel.status"
refuse systemctl is-active --quiet mihomo-tui-e2e.service
grep_out ' ERROR ' "$W/tui.log"

exit $((fail > 0))
