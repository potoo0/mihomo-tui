# Sourced by the `tui` wrapper, by `case.sh tape` and by `run.sh --shell`, so a tape's
# `Type "tui"` and a human typing `tui` run the same command in the same environment.
# E2E_CASE is set by the harness; a case may override variables in its own env.sh.
export PATH=/opt/bin:/usr/local/bin:$PATH
export FONTCONFIG_FILE=/src/tests/e2e/lib/fonts.conf
export LANG=C.UTF-8

W=/work/${E2E_CASE:?E2E_CASE is not set}
export W
export XDG_CONFIG_HOME=$W/xdg/config XDG_DATA_HOME=$W/xdg/data
export XDG_CACHE_HOME=$W/xdg/cache XDG_STATE_HOME=$W/xdg/state
# A real session has one; without it the TUI falls back to the cache directory for
# lock and process.json.
export XDG_RUNTIME_DIR=$W/xdg/runtime
# Every case writes the TUI log here (log-file in tui.yaml), so tapes and check.sh
# can read it.
export TUI_LOG=$W/tui.log

# Keep the startup release check off the network, like docs/demo/recording/run-tui.sh.
# A case that needs the network unsets these in its env.sh.
export HTTP_PROXY=http://127.0.0.1:9 HTTPS_PROXY=http://127.0.0.1:9 ALL_PROXY=http://127.0.0.1:9
export http_proxy=$HTTP_PROXY https_proxy=$HTTPS_PROXY all_proxy=$ALL_PROXY
export NO_PROXY=127.0.0.1,localhost no_proxy=127.0.0.1,localhost

case_env=/src/tests/e2e/cases/$E2E_CASE/env.sh
if [ -f "$case_env" ]; then . "$case_env"; fi
