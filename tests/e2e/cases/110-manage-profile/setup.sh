#!/usr/bin/env bash
set -euo pipefail
. /src/tests/e2e/lib/fixtures.sh

setup_direct
cp "$fixtures/sources/minimal.yaml" "$W/local.yaml"
