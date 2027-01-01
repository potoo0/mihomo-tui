#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

render "$fixtures/tui/client.yaml" "$W/tui.yaml"
