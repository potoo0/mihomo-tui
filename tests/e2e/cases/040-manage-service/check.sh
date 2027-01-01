#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

unit=/etc/systemd/system/mihomo-tui-e2e.service
expect systemctl is-active --quiet mihomo-tui-e2e.service
grep_in 'Environment=SAFE_PATHS="/etc/mihomo config"' "$unit"

# The running Core received SAFE_PATHS for the configuration outside its data directory.
pid=$(systemctl show -p MainPID --value mihomo-tui-e2e.service)
expect test "$pid" -gt 0
text_in '^SAFE_PATHS=/etc/mihomo config$' "$(tr '\0' '\n' </proc/"$pid"/environ)"

# The Profile replaced the initial configuration and the Core serves it.
grep_in 'MATCH,DIRECT' "/etc/mihomo config/config.yaml"
grep_in 'log-level: info' "/etc/mihomo config/config.yaml"
expect curl -fsS -m 5 -H 'Authorization: Bearer e2e-secret' http://127.0.0.1:19096/version
grep_in '"log-level"[[:space:]]*:[[:space:]]*"info"' "$W/live.json"
grep_out ' ERROR ' "$W/tui.log"

exit $((fail > 0))
