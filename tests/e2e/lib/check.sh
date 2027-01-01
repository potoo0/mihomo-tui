# Helpers for case check.sh scripts. They run as root with W and E2E_CASE set; the
# script exits with the number of failures.
fail=0
ok() { echo "ok: $*"; }
bad() { echo "FAIL: $*"; fail=$((fail + 1)); }

# expect <command...>: the command must succeed.
expect() {
  if "$@" >/dev/null 2>&1; then ok "$*"; else bad "$*"; fi
}

# refuse <command...>: the command must fail.
refuse() {
  if "$@" >/dev/null 2>&1; then bad "$* (unexpectedly succeeded)"; else ok "refused: $*"; fi
}

# grep_in <pattern> <file> / grep_out <pattern> <file>
grep_in() {
  [[ -f $2 ]] || { bad "$2 is missing"; return; }
  if grep -q -- "$1" "$2"; then ok "$2 contains $1"; else bad "$2 lacks $1"; fi
}
grep_out() {
  [[ -f $2 ]] || { bad "$2 is missing"; return; }
  if grep -q -- "$1" "$2"; then bad "$2 contains $1"; else ok "$2 lacks $1"; fi
}

# text_in <pattern> <text>: command output must contain the pattern.
text_in() {
  if grep -q -- "$1" <<<"$2"; then ok "output contains $1"; else bad "output lacks $1: $2"; fi
}

# The Direct Core must not outlive the case.
expect_no_core() {
  if pgrep -u tester -x mihomo >/dev/null; then
    bad "a mihomo process still runs as tester"
  else
    ok "no mihomo process"
  fi
}
