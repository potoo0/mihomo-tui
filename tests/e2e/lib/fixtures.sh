# Helpers for case setup.sh scripts. They run as root with W and E2E_CASE set.
fixtures=/src/tests/e2e/fixtures

# render <template> <dest> [-e <sed-expr>]...: replace __WORK__ and any extra placeholders.
render() {
  local template=$1 dest=$2
  shift 2
  sed -e "s|__WORK__|$W|g" "$@" "$template" >"$dest"
}

# seed_profile <id> <fixture>: installs fixtures/profiles/<fixture> as profile <id> under
# the TUI's data directory, with its source file copied to $W/sources/<fixture>.yaml.
seed_profile() {
  local id=$1 fixture=$2
  local dir=$W/xdg/data/mihomo-tui/profiles/$id
  mkdir -p "$dir" "$W/sources"
  render "$fixtures/profiles/$fixture/metadata.yaml" "$dir/metadata.yaml"
  cp "$fixtures/sources/$fixture.yaml" "$dir/source.yaml"
  cp "$fixtures/sources/$fixture.yaml" "$W/sources/$fixture.yaml"
}

# A tester-owned Core under $HOME is trusted without a prompt; /usr/local/bin/mihomo is not.
install_home_core() {
  install -d -o tester -g tester -m 0755 /home/tester/.local/bin
  install -o tester -g tester -m 0755 /usr/local/bin/mihomo /home/tester/.local/bin/mihomo
}

# Render only the TUI config so cases can choose the Core and initial files.
render_direct() {
  local core=$1
  local data=${2:-$W/mihomo}
  local config=${3:-$data/config.yaml}
  local api=${4:-http://127.0.0.1:19096}
  render "$fixtures/tui/direct.yaml" "$W/tui.yaml" \
    -e "s|__API__|$api|" \
    -e "s|__CORE__|$core|" \
    -e "s|__DATA__|$data|" \
    -e "s|__CONFIG__|$config|"
}

# A trusted Direct Core with a working configuration and no applied Profile yet.
setup_direct() {
  install_home_core
  render_direct /home/tester/.local/bin/mihomo
  mkdir -p "$W/mihomo"
  render "$fixtures/mihomo/initial.yaml" "$W/mihomo/config.yaml"
}

# Prepare the protected paths and configuration. Each case controls the unit.
setup_service() {
  local data=${1:-/var/lib/mihomo}
  local config=${2:-/etc/mihomo/config.yaml}
  install -d -m 0755 "$data" "$(dirname "$config")"
  render "$fixtures/mihomo/initial.yaml" "$config"
  chmod 0644 "$config"
  render "$fixtures/tui/service.yaml" "$W/tui.yaml" \
    -e "s|__DATA__|$data|" \
    -e "s|__CONFIG__|$config|"
}
