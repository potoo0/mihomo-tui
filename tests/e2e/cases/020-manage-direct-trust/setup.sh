#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

# The root-owned Core is outside $HOME, so the first Apply asks for trust. The
# configuration lives outside the data directory, so a reload needs SAFE_PATHS.
render_direct /usr/local/bin/mihomo "$W/var/mihomo/my-data" "$W/etc/config.yaml"
mkdir -p "$W/var/mihomo/my-data" "$W/etc"

seed_profile profile-minimal minimal
# Keep the saved snapshot unchanged until the Profile is updated in the TUI.
sed -i 's/^log-level: info$/log-level: warning/' "$W/sources/minimal.yaml"
