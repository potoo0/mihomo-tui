#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

setup_direct
seed_profile profile-minimal minimal
# Start with a third value, distinct from either Override.
sed -i 's/^log-level: warning$/log-level: info/' "$W/mihomo/config.yaml"
