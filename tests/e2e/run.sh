#!/usr/bin/env bash
# Manage E2E harness: one container per case under tests/e2e/cases, driven by betamax tapes.
#
# Usage:
#   tests/e2e/run.sh                          # every case, in numeric order
#   tests/e2e/run.sh --list
#   tests/e2e/run.sh 010                       # cases whose directory name contains the text;
#   tests/e2e/run.sh manage-service$           # ^ and $ anchor it, so this is 040 only
#   tests/e2e/run.sh --shell 040              # set the case up and open a shell instead of the tape
#   tests/e2e/run.sh --root 040-manage-service  # run the TUI as root (Privilege::Root)
#   tests/e2e/run.sh --keep manage-service    # keep the container after the run
#
#   tests/e2e/run.sh --jobs 4                 # cases running at once (default 4, 1 = sequential)
#   tests/e2e/run.sh --validate               # betamax validate, on the host, no containers
#   tests/e2e/run.sh --build | --clean
#
# Environment:
#   E2E_RUNTIME  docker or podman (auto-detect, prefer Docker when both are installed)
#   TUI_BIN      default target/x86_64-unknown-linux-musl/release/mihomo-tui (parent mounted read-only)
#   MIHOMO_BIN   default target/demo-tools/mihomo
#   BETAMAX_BIN  default target/demo-tools/betamax
#   FONT_DIR     default target/demo-tools/font
#   E2E_SKIP_ONLINE=1  skip cases whose env.sh declares E2E_ONLINE=1
#
# Exit status is non-zero when any case fails; every selected case still runs.
set -euo pipefail

e2e_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd -- "$e2e_dir/../.." && pwd)
cases_dir=$e2e_dir/cases
results_dir=$e2e_dir/_results
image=mihomo-tui-e2e

TUI_BIN=${TUI_BIN:-$repo_root/target/x86_64-unknown-linux-musl/release/mihomo-tui}
MIHOMO_BIN=${MIHOMO_BIN:-$repo_root/target/demo-tools/mihomo}
BETAMAX_BIN=${BETAMAX_BIN:-$repo_root/target/demo-tools/betamax}
FONT_DIR=${FONT_DIR:-$repo_root/target/demo-tools/font}

usage() { sed -n '2,/^# Exit status/p' "${BASH_SOURCE[0]}"; }

is_online() { grep -qsE '^(export )?E2E_ONLINE=1$' "$cases_dir/$1/env.sh"; }

# A query is a substring of a case's directory name; ^ and $ anchor its start or end.
query_matches() {
  local dir=$1 query=$2 start='' end=''
  [[ $query == ^* ]] && start=1 && query=${query#^}
  [[ $query == *\$ ]] && end=1 && query=${query%\$}
  [[ -n $query ]] || return 1
  if [[ -n $start && -n $end ]]; then [[ $dir == "$query" ]]
  elif [[ -n $start ]]; then [[ $dir == "$query"* ]]
  elif [[ -n $end ]]; then [[ $dir == *"$query" ]]
  else [[ $dir == *"$query"* ]]
  fi
}

# Expands the queries into the sorted, deduplicated list of case directories.
select_cases() {
  local query dir found
  declare -A chosen=()
  for query in "$@"; do
    query=${query#cases/}
    query=${query%/case.tape}
    found=0
    for dir in "${available[@]}"; do
      if query_matches "$dir" "$query"; then chosen[$dir]=1 found=1; fi
    done
    if (( ! found )); then
      echo "No case matches: $query" >&2
      echo "Known cases:" >&2
      printf '  %s\n' "${available[@]}" >&2
      return 1
    fi
  done
  for dir in "${available[@]}"; do
    if (( $# )) && [[ -z ${chosen[$dir]:-} ]]; then continue; fi
    if (( ! shell )) && [[ ${E2E_SKIP_ONLINE:-0} == 1 ]] && is_online "$dir"; then
      echo "SKIP $dir (online)"
      continue
    fi
    cases+=("$dir")
  done
}

check_tools() {
  local missing=0
  [[ -f $TUI_BIN && -x $TUI_BIN ]] || {
    echo "TUI_BIN is not executable: $TUI_BIN" >&2
    echo "Build it with: rustup target add x86_64-unknown-linux-musl" >&2
    echo "             cargo build --release --locked --target x86_64-unknown-linux-musl" >&2
    echo "(Do not set the linker to a distribution musl-gcc; see AGENTS.md.)" >&2
    missing=1
  }
  [[ -x $MIHOMO_BIN ]] || { echo "MIHOMO_BIN is not executable: $MIHOMO_BIN" >&2; missing=1; }
  [[ -x $BETAMAX_BIN ]] || { echo "BETAMAX_BIN is not executable: $BETAMAX_BIN" >&2; missing=1; }
  [[ -d $FONT_DIR ]] || { echo "FONT_DIR is not a directory: $FONT_DIR" >&2; missing=1; }
  (( ! missing ))
}

select_runtime() {
  runtime=${E2E_RUNTIME:-}
  if [[ -z $runtime ]]; then
    if command -v docker >/dev/null; then
      runtime=docker
    elif command -v podman >/dev/null; then
      runtime=podman
    else
      echo "Install Docker or Podman to run E2E cases" >&2
      exit 1
    fi
  fi
  case $runtime in
    docker) run_flags=(--privileged --cgroupns=host --tmpfs /run --tmpfs /run/lock) ;;
    # Podman provides /run and a writable cgroup tree for systemd. The generated
    # Mihomo unit also requests capabilities absent from Podman's default set.
    podman)
      run_flags=(--systemd=always --cap-add="NET_ADMIN,NET_RAW,SYS_TIME,SYS_PTRACE,DAC_READ_SEARCH")
      ;;
    *) echo "E2E_RUNTIME must be docker or podman" >&2; exit 2 ;;
  esac
  command -v "$runtime" >/dev/null || { echo "$runtime is not installed" >&2; exit 1; }
  "$runtime" info >/dev/null
  echo "Container runtime: $runtime"
}

ensure_image() {
  if (( build )) || ! "$runtime" image inspect "$image" >/dev/null 2>&1; then
    "$runtime" build -t "$image" "$e2e_dir" >&2
  fi
}

up_container() {
  local container=$1 removed
  if removed=$("$runtime" rm -f "$container" 2>/dev/null) && [[ -n $removed ]]; then
    echo "Removed existing container: $container"
  fi
  "$runtime" run -d --name "$container" \
    --label mihomo-tui.e2e "${run_flags[@]}" \
    -v "$e2e_dir:/src/tests/e2e:ro" \
    -v "${TUI_BIN%/*}:/opt/tui:ro" -e "TUI_BIN=/opt/tui/${TUI_BIN##*/}" \
    -v "$MIHOMO_BIN:/opt/bin/mihomo:ro" \
    -v "$BETAMAX_BIN:/opt/bin/betamax:ro" \
    -v "$FONT_DIR:/opt/fonts/maple:ro" \
    --tmpfs /work:exec \
    --memory 256m --memory-swap 256m \
    "$image" >/dev/null || return 1
  # `starting` and `initializing` mean not yet, and so does an empty answer: while several
  # containers boot at once, the first exec may fail or systemctl may not reach dbus yet.
  # Every other state, degraded included, means systemd is up.
  local state attempt
  for ((attempt = 0; attempt < 150; attempt++)); do
    state=$("$runtime" exec "$container" systemctl is-system-running 2>/dev/null || true)
    case $state in
      '' | starting | initializing) sleep 0.4 ;;
      *) return 0 ;;
    esac
  done
  echo "systemd did not start in $container" >&2
  "$runtime" logs --tail 20 "$container" >&2
  return 1
}

print_list() {
  local dir desc tag
  for dir in "${available[@]}"; do
    desc=$(sed -n '1s/^# *//p' "$cases_dir/$dir/case.tape")
    tag=
    is_online "$dir" && tag=' (online)'
    printf '%-28s %s%s\n' "$dir" "$desc" "$tag"
  done
}

build=0 as_root=0 keep=0 shell='' jobs_n=4 mode=run
selected=()
while (($#)); do
  case $1 in
    --help | -h)
      usage
      exit 0
      ;;
    --list)
      mode=list
      ;;
    --validate)
      mode=validate
      ;;
    --build)
      build=1
      ;;
    --clean)
      mode=clean
      ;;
    --shell)
      shell=1
      ;;
    --root)
      as_root=1
      ;;
    --keep)
      keep=1
      ;;
    --jobs | -j)
      [[ ${2:-} =~ ^[1-9][0-9]*$ ]] || { echo "--jobs needs a positive integer" >&2; exit 2; }
      jobs_n=$2
      shift
      ;;
    --*)
      echo "Unknown option: $1" >&2
      usage >&2
      exit 2
      ;;
    *)
      selected+=("$1")
      ;;
  esac
  shift
done

case $mode in
  validate)
    [[ -x $BETAMAX_BIN ]] || { echo "BETAMAX_BIN is not executable: $BETAMAX_BIN" >&2; exit 1; }
    exec "$BETAMAX_BIN" validate "$cases_dir"/*/case.tape
    ;;
  clean)
    select_runtime
    "$runtime" ps -aq --filter label=mihomo-tui.e2e | xargs -r "$runtime" rm -f >/dev/null
    rm -rf "$results_dir"
    echo "Removed mihomo-tui E2E containers from $runtime and $results_dir"
    exit 0
    ;;
esac

# Read the directory once. A failed scan must not look like an empty suite.
names=$(find "$cases_dir" -mindepth 1 -maxdepth 1 -type d -printf '%f\n' | sort)
[[ -n $names ]] || { echo "No E2E cases in $cases_dir" >&2; exit 1; }
mapfile -t available <<<"$names"
if [[ $mode == list ]]; then
  print_list
  exit 0
fi

cases=()
select_cases "${selected[@]}"
if (( ! shell )) && (( ${#cases[@]} == 0 )); then
  echo "Every selected case was skipped."
  exit 0
fi
check_tools
# Mount the directory so a running container sees Cargo replace the executable on rebuild.
TUI_BIN=$(realpath -- "$TUI_BIN")
select_runtime
ensure_image

if (( shell )); then
  ((${#cases[@]} == 1)) || { echo "--shell needs exactly one case; the query matched ${#cases[@]}" >&2; exit 2; }
  dir=${cases[0]}
  container=e2e-$dir
  up_container "$container"
  "$runtime" exec -e "E2E_CASE=$dir" "$container" bash /src/tests/e2e/lib/provision.sh
  "$runtime" exec -e "E2E_CASE=$dir" "$container" bash /src/tests/e2e/lib/case.sh setup "$dir"
  user=tester
  (( as_root )) && user=root
  enter=("$runtime" exec -it -u "$user" -e "E2E_CASE=$dir" "$container" bash /src/tests/e2e/lib/case.sh shell "$dir")
  echo "Container $container is up; the TUI is the \`tui\` command. Exit leaves it running; re-enter with:"
  echo "  \$ ${enter[*]}"
  "${enter[@]}"
  exit 0
fi

# Colors on a terminal only; the logs written to _results stay plain.
if [[ -t 1 ]]; then
  red=$'\e[31m' green=$'\e[32m' reset=$'\e[0m'
else
  red='' green='' reset=''
fi

# `docker exec` forwards SIGINT to the container and then exits normally, so bash would
# treat Ctrl+C as "the child handled it" and go on with the next case. Record the interrupt
# instead: no new case starts, the ones already running finish, and the run stops.
interrupted=0
on_interrupt() {
  interrupted=1
  printf '\n%sInterrupted%s: no new cases will start.\n' "$red" "$reset" >&2
}
trap on_interrupt INT TERM

# A nonempty case_reason records failure without aborting cleanup or the next case.
case_body() {
  local dir=$1 container=$2 log=$3 user=tester tape_status=0
  if ! up_container "$container" >>"$log" 2>&1; then
    case_reason="the container did not start"
  elif (( interrupted )); then
    case_reason="interrupted"
  elif ! "$runtime" exec -e "E2E_CASE=$dir" "$container" bash /src/tests/e2e/lib/provision.sh >>"$log" 2>&1 \
    || ! "$runtime" exec -e "E2E_CASE=$dir" "$container" bash /src/tests/e2e/lib/case.sh setup "$dir" >>"$log" 2>&1; then
    case_reason="provision or setup failed"
  elif (( ! as_root )) && ! "$runtime" exec -u tester "$container" sudo -k >>"$log" 2>&1; then
    case_reason="could not clear the sudo ticket"
  else
    (( as_root )) && user=root
    "$runtime" exec -u "$user" -e "E2E_CASE=$dir" "$container" \
      bash /src/tests/e2e/lib/case.sh tape "$dir" >>"$log" 2>&1 || tape_status=$?
    if (( interrupted )); then
      case_reason="interrupted"
    elif (( tape_status )); then
      case_reason="the tape failed"
    elif ! "$runtime" exec -e "E2E_CASE=$dir" "$container" \
      bash /src/tests/e2e/lib/case.sh check "$dir" >>"$log" 2>&1; then
      case_reason="check.sh failed"
    fi
  fi
}

# Call directly so Bash keeps errexit enabled for unexpected errors in both modes.
run_case() {
  local dir=$1 container=e2e-$1 dest=$results_dir/$1 log=$out/$1.log
  local started=$SECONDS oom line detail
  case_reason=
  echo "== $dir"
  if ! rm -rf "$dest" || ! mkdir -p "$dest" || ! : >"$log"; then
    case_reason="could not prepare the results directory or log"
    echo "FAIL $dir ($case_reason)" >&2
    return 0
  fi

  case_body "$dir" "$container" "$log"
  if [[ -n $case_reason ]]; then
    oom=$("$runtime" inspect -f '{{.State.OOMKilled}}' "$container" 2>/dev/null) || oom=false
    if [[ $oom == true ]]; then case_reason="hit the memory limit"; fi
  fi

  # Stream the tmpfs contents out before removing the container. Keep the original
  # failure if setup ended before the work directory existed.
  if ! "$runtime" exec "$container" tar -C "/work/$dir" -cf - . 2>>"$log" \
    | tar -xf - -C "$dest" 2>>"$log"; then
    case_reason=${case_reason:-could not collect results}
  fi
  if (( keep )); then
    echo "Kept $container: $runtime exec -it -u tester -w /work/$dir -e E2E_CASE=$dir $container bash"
  elif ! "$runtime" rm -f "$container" >/dev/null 2>>"$log"; then
    case_reason=${case_reason:-could not remove container}
  fi
  if sed 's/\x1b\[[0-9;]*m//g' "$log" >"$dest/run.log"; then
    log=$dest/run.log
  else
    case_reason=${case_reason:-could not save run.log}
  fi

  line=$(printf '%-22s %5ds' "$dir" "$((SECONDS - started))")
  if [[ -z $case_reason ]]; then
    printf '%sPASS %s%s\n' "$green" "$line" "$reset"
    return 0
  fi
  # Skip empty rows of the captured terminal so the actual error stays visible.
  sed '/│ *$/d' "$log" | tail -n 20 || true
  if [[ -f $dest/check.log ]]; then
    detail=$(grep '^FAIL' "$dest/check.log" | tail -n 1) || detail=$(tail -n 1 "$dest/check.log") || detail=''
    line+=$'\n      check.log: '"$detail"
  fi
  printf '%sFAIL %s  (%s)%s\n' "$red" "$line" "$case_reason" "$reset"
}

out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT

completed=0
failures=0
if (( jobs_n <= 1 )); then
  for dir in "${cases[@]}"; do
    if (( interrupted )); then break; fi
    run_case "$dir"
    [[ -z $case_reason ]] || failures=$((failures + 1))
    completed=$((completed + 1))
  done
else
  # Cases run in the background, each writing to its own file; results are printed in case
  # order as soon as the preceding cases are done, so the output reads like a sequential run.
  declare -A running=() finished=()
  next=0
  print_ready() {
    local dir
    while (( next < ${#cases[@]} )) && [[ -n ${finished[${cases[next]}]:-} ]]; do
      dir=${cases[next]}
      if ! cat "$out/$dir.out"; then
        echo "FAIL $dir (could not read worker output)" >&2
        finished[$dir]=1
      elif (( finished[$dir] > 1 )); then
        echo "FAIL $dir (worker exited with status ${finished[$dir]})" >&2
      fi
      if (( finished[$dir] != 0 )); then
        failures=$((failures + 1))
      fi
      completed=$((completed + 1))
      next=$((next + 1))
    done
  }
  reap() {
    local dir
    # Ctrl+C interrupts sleep too. Keep waiting for the workers that already started.
    sleep 0.2 || (( interrupted ))
    for dir in "${!running[@]}"; do
      if ! kill -0 "${running[$dir]}" 2>/dev/null; then
        finished[$dir]=0
        wait "${running[$dir]}" || finished[$dir]=$?
        unset "running[$dir]"
      fi
    done
    print_ready
  }
  for dir in "${cases[@]}"; do
    while (( ! interrupted && ${#running[@]} >= jobs_n )); do
      reap
    done
    if (( interrupted )); then break; fi
    {
      run_case "$dir"
      [[ -z $case_reason ]]
    } >"$out/$dir.out" 2>&1 &
    running[$dir]=$!
  done
  while (( ${#running[@]} )); do
    reap
  done
fi

(( ! interrupted )) || printf '%sInterrupted: %d case(s) not run.%s\n' "$red" "$(( ${#cases[@]} - completed ))" "$reset"
echo "Results: $results_dir"
(( ! interrupted && ! failures ))
