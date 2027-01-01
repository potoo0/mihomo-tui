#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

setup_direct
seed_profile profile-minimal minimal
cp "$W/mihomo/config.yaml" "$W/before.yaml"
