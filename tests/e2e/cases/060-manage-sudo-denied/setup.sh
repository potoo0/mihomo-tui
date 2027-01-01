#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

setup_service

# The unit is installed as root (Privilege::Root, no prompt) and left inactive; the tape
# starts it as tester.
/opt/bin/mihomo-tui --config "$W/tui.yaml" core install >/dev/null
