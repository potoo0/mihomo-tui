#!/usr/bin/env bash
# Runs once per container as root: put the Core where Service mode requires it and
# install the `tui` wrapper that every case, tape or human, starts the TUI with.
set -euo pipefail

# Keep the same command for wrappers and setup scripts even with a custom binary name.
ln -s "$TUI_BIN" /opt/bin/mihomo-tui

# Service mode refuses an executable that is not root-owned and protected.
install -m 0755 -o root -g root /opt/bin/mihomo /usr/local/bin/mihomo

cat > /usr/local/bin/tui <<'EOF'
#!/bin/bash
set -euo pipefail
. /src/tests/e2e/lib/env.sh
mkdir -p "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_CACHE_HOME" "$XDG_STATE_HOME"
mkdir -p -m 700 "$XDG_RUNTIME_DIR"
exec mihomo-tui --config "$W/tui.yaml" --runtime-config=false "$@"
EOF
chmod 0755 /usr/local/bin/tui

# `free` shows the host's /proc/meminfo; `mem` shows this container's cgroup usage and the
# limit run.sh set. Use the parent of PID 1's init.scope in either cgroup namespace.
cat > /usr/local/bin/mem <<'EOF'
#!/bin/sh
cg=/sys/fs/cgroup$(dirname "$(cut -d: -f3 /proc/1/cgroup)")
current=$(( $(cat "$cg/memory.current") / 1048576 ))
limit=$(cat "$cg/memory.max")
[ "$limit" = max ] && limit='no limit' || limit="$(( limit / 1048576 ))MiB"
echo "${current}MiB / $limit"
EOF
chmod 0755 /usr/local/bin/mem

systemctl daemon-reload
