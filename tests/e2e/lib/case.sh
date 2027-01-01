#!/usr/bin/env bash
# Container-side entry point of the harness: case.sh setup|tape|check|shell <case-dir>
# setup and check run as root, tape and shell as the user run.sh chose.
set -euo pipefail

stage=$1
dir=$2
export E2E_CASE=$dir
here=/src/tests/e2e
case_dir=$here/cases/$dir
work=/work/$dir

case $stage in
  setup)
    rm -rf "$work"
    mkdir -p "$work"
    if [[ -f $case_dir/setup.sh ]]; then
      W=$work bash "$case_dir/setup.sh"
    fi
    # Mihomo downloads its geo databases when a rule needs them, and the Core has no network
    # here, so such a case would die at startup ("can't initial GeoIP"). See AGENTS.md.
    if grep -rEl --include='*.yaml' -e 'GEOIP,' -e 'GEOSITE,' -e 'geosite:' "$work" >/dev/null 2>&1; then
      echo "geo rules (GEOIP/GEOSITE/geosite) are not supported in E2E cases; see AGENTS.md" >&2
      exit 1
    fi
    chown -R tester:tester "$work"
    ;;
  tape)
    . "$here/lib/env.sh"
    cd "$work"
    status=0
    betamax run "$case_dir/case.tape" --failure-dir "$work/betamax-failures" || status=$?
    # A Ctrl+C reaching betamax can leave betamax exiting 0. Every
    # tape ends by writing its final state, so a tape without it was cut short.
    if (( ! status )) && [[ ! -f $work/final.state.json ]]; then
      echo "the tape ended without writing final.state.json" >&2
      status=1
    fi
    exit "$status"
    ;;
  check)
    [[ -f $case_dir/check.sh ]] || exit 0
    # The log is collected with the case; run.sh prints its tail on failure.
    if ! W=$work bash "$case_dir/check.sh" >"$work/check.log" 2>&1; then
      echo "check.sh failed, see check.log" >&2
      exit 1
    fi
    ;;
  shell)
    . "$here/lib/env.sh"
    cd "$work"
    export PS1='e2e$ '
    exec bash -i
    ;;
  *)
    echo "unknown stage: $stage" >&2
    exit 2
    ;;
esac
