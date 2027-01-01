#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

# Exercise systemd argument and SAFE_PATHS handling with spaces in both directories.
setup_service "/var/lib/mihomo/my data" "/etc/mihomo config/config.yaml"
seed_profile profile-minimal minimal
