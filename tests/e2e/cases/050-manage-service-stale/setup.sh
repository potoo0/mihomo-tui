#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

setup_service

# A unit from before SAFE_PATHS support, already running a configuration outside its data
# directory: the TUI must warn, and a reload must fail without restarting the service.
render "$fixtures/systemd/mihomo-tui-e2e-stale.service" /etc/systemd/system/mihomo-tui-e2e.service
chmod 0644 /etc/systemd/system/mihomo-tui-e2e.service
systemctl daemon-reload
systemctl start mihomo-tui-e2e.service

seed_profile profile-minimal minimal
