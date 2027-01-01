#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

# A tester-owned Core under $HOME is trusted without a prompt.
install_home_core

# Relative paths resolve against the configuration directory; `..` must be normalized
# before use. No configuration yet: the first Start has to name the remedy.
render_direct /home/tester/.local/bin/mihomo ./x/../mihomo ./mihomo/config.yaml
mkdir -p "$W/mihomo"

seed_profile profile-minimal minimal
seed_profile profile-invalid invalid
