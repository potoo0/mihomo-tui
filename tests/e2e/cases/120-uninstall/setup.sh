#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

setup_direct
seed_profile profile-minimal minimal
data=$W/xdg/data/mihomo-tui
mkdir -p "$data/overrides"
touch "$data/overrides/local.yaml" "$W/tui.runtime.yaml" "$W/tui.log"
# Exercise self-removal on a disposable copy inside the container.
cp /opt/bin/mihomo-tui "$W/local-tui"
