#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

install_home_core
render_direct /home/tester/.local/bin/mihomo "$W/mihomo" "$W/mihomo/config.yaml" "unix:$W/run/mihomo.sock"
mkdir -p "$W/mihomo" "$W/run"

seed_profile profile-minimal minimal
# Keep the saved snapshot unchanged until the Profile is updated in the TUI.
sed -i 's/^log-level: info$/log-level: warning/' "$W/sources/minimal.yaml"
