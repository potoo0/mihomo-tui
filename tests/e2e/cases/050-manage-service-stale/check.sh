#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

# The rejected reload did not restart the service; Uninstall removed the unit.
grep_in '"reloaded": false' "$W/xdg/data/mihomo-tui/applied.json"
grep_in 'log-level: info' /etc/mihomo/config.yaml
expect cmp -s "$W/entered.before" "$W/entered.after"
refuse test -e /etc/systemd/system/mihomo-tui-e2e.service
refuse systemctl is-active --quiet mihomo-tui-e2e.service
grep_in 'Profile apply failed' "$W/tui.log"
grep_in 'Mihomo could not reload it' "$W/tui.log"

exit $((fail > 0))
