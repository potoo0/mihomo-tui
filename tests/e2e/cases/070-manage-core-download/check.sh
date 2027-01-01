#!/usr/bin/env bash
set -uo pipefail
. /src/tests/e2e/lib/check.sh

expect test -x "$W/bin/mihomo"
text_in 'v1.19.32' "$("$W/bin/mihomo" -v 2>&1)"

exit $((fail > 0))
