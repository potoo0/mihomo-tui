#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

render_direct "$W/bin/mihomo"
mkdir -p "$W/mihomo" "$W/bin"
