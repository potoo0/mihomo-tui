
[![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/)
[![Live Demo](https://img.shields.io/badge/Live_Demo-Try_Online-FF865B?style=flat&logo=cloudflare&logoColor=white)](https://demo.mihomo-tui.workers.dev/)

## Features

- Cross-platform support (macOS, Windows, Linux)
- Intuitive keyboard only control
- Real-time traffic and memory monitoring
- Proxy and proxy group management with latency testing
- Connection tracking
- Rule viewer with filtering and toggleable disabled states (meta >= v1.19.19)
- Live log streaming
- Core configuration editor with JSON5 comments and integrated system actions (Reload, Restart, etc.)
- Local Core management through Profiles, Overrides, and service control (Linux only for now)

**[Try it in your browser](https://demo.mihomo-tui.workers.dev/)** · [Screenshots](./docs/screenshots)

Run mihomo-tui in an isolated Alpine Linux environment in your browser
using WebAssembly. No installation required.

![demo](https://github.com/potoo0/mihomo-tui/releases/download/media-assets/demo.gif)
> Generated with [Betamax](https://github.com/joshka/betamax).
> The terminal font shown in the demo GIF is [Maple Mono](https://github.com/subframe7536/maple-font),
> licensed under the [SIL Open Font License 1.1](https://scripts.sil.org/OFL).

## Installation

### From binaries (Linux, macOS, Windows)

#### Via Script (Recommended)

Install the latest version to `~/.local/bin`:

```bash
curl -sSfL https://raw.githubusercontent.com/potoo0/mihomo-tui/main/install.sh | sh
# or
wget -O- -nv https://raw.githubusercontent.com/potoo0/mihomo-tui/main/install.sh | sh
```

Or a specific version and custom directory:

```bash
# Install v0.4.4 to /usr/local/bin
curl -sSfL https://raw.githubusercontent.com/potoo0/mihomo-tui/main/install.sh | sh -s -- -b /usr/local/bin v0.4.4
```

#### Manual Download

1. Download the [latest release binary](https://github.com/potoo0/mihomo-tui/releases)
2. Set the `PATH` environment variable

### With Nix (Linux, macOS)

Install from Nixpkgs unstable:

```bash
nix profile add nixpkgs/nixpkgs-unstable#mihomo-tui
```

If `nix-command` or `flakes` is disabled, use:

```bash
nix --extra-experimental-features 'nix-command flakes' \
  profile add nixpkgs/nixpkgs-unstable#mihomo-tui
```

### Arch Linux (AUR)

A community-maintained binary package is available on the
[AUR](https://aur.archlinux.org/packages/mihomo-tui-bin).

Install with an AUR helper such as `yay`:

```bash
yay -S mihomo-tui-bin
```

### With Cargo (Linux, macOS, Windows)

Installation via cargo:

```bash
rustup update stable

git clone https://github.com/potoo0/mihomo-tui && cd mihomo-tui
cargo install --path . --locked
```

## Usage

```
$ mihomo-tui -h
Usage: mihomo-tui [OPTIONS] [COMMAND]

Commands:
  update     Update mihomo-tui
  uninstall  Uninstall the managed Core and optionally remove mihomo-tui and local data
  core       Manage the local Mihomo Core
  help       Print this message or the help of the given subcommand(s)

Options:
  -c, --config <CONFIG_FILE>
          Path to config file (default: /home/you/.config/mihomo-tui/config.yaml). Runtime UI/proxy settings are saved
          to the sidecar file next to it (default: /home/you/.config/mihomo-tui/config.runtime.yaml), unless runtime-config is false
      --runtime-config [<BOOL>]
          Load and save runtime UI/proxy settings (no value means true; omitted uses config) [possible values: true, false]
      --update
          Deprecated. Use the `update` command instead.
  -h, --help
          Print help
  -V, --version
          Print version
```

## Interface language

English is the default. Press uppercase `L` in the main view to switch between English and
简体中文; the header's `[L]` indicator shows the active language. The choice is saved like
the other runtime settings unless `runtime-config` is disabled, and `ui.language` in the
main configuration sets the language the TUI starts in while no saved choice exists.

Only interface text is translated: configuration keys, API values, node names and log
content stay as they are. See [localization maintenance](docs/localization.md) for the
module design, the filter field aliases, and how to add a language.

## Configuration

The default location of the file depends on your OS:

- Linux: `$HOME/.config/mihomo-tui/config.yaml`
- macOS: `$HOME/Library/Application Support/io.github.potoo0.mihomo-tui/config.yaml`
- Windows: `%APPDATA%/potoo0/mihomo-tui/config/config.yaml`

Runtime UI/proxy settings are loaded from and saved to the sidecar next to the main
configuration file (for example, `config.runtime.yaml`). Set `runtime-config: false`
in the main configuration to disable both loading and saving. Changes made in the
UI still apply for the current session, and existing sidecar files are preserved.
The option defaults to `true` when omitted and takes effect on startup. Re-enabling
it loads the existing sidecar again. It does not affect Mihomo core configuration.

Use `mihomo-tui --runtime-config true` or `mihomo-tui --runtime-config false` to
override this setting for the current launch. `mihomo-tui --runtime-config` is
equivalent to `mihomo-tui --runtime-config true`. When the argument is omitted,
the main configuration's `runtime-config` value is used.

A minimal config.yaml follows. The schema line lets your editor validate the file,
describe every key, and complete the ones left out here:

```yaml
# yaml-language-server: $schema=https://github.com/potoo0/mihomo-tui/releases/latest/download/config.schema.json
mihomo-api: http://127.0.0.1:9093

# Log filtering directives, as in RUST_LOG; defaults to error.
log-level: error

proxy-setting:
  # `medium,high` latency thresholds in milliseconds.
  latency-threshold: "500,1000"
```

`mihomo-api` accepts one of three scalar forms:

```yaml
# HTTP/HTTPS
mihomo-api: http://127.0.0.1:9093

# Unix socket (`unix:` followed by an absolute path or a path relative to the config directory)
mihomo-api: unix:/run/mihomo/mihomo.sock
# mihomo-api: unix:mihomo.sock

# Windows named pipe (single quotes preserve backslashes in YAML)
mihomo-api: '\\.\pipe\mihomo'
```

The matching Mihomo core settings are `external-controller`, `external-controller-unix`, and
`external-controller-pipe`. Mihomo does not validate `secret` for Unix socket or Windows named
pipe API access. Protect IPC endpoints with Unix file permissions or Windows named pipe ACLs;
`mihomo-tui` sends the configured secret only over HTTP/HTTPS.

For the full default config, see [.config/config.yaml](./.config/config.yaml).

### Manage a local Core on Linux

To run Mihomo under your own account, add this block to your TUI configuration and
adjust the paths. Relative paths resolve from the directory containing that file.

```yaml
manage:
  mode: direct
  core-path: /home/you/.local/bin/mihomo
  # Use a dedicated data directory. Its path must include a directory named mihomo.
  data-dir: /home/you/.config/mihomo
  config-path: /home/you/.config/mihomo/config.yaml
  log-max-archives: 8
```

Use HTTP or a Unix socket for `mihomo-api`. Applying a Profile configures the Core's
controller from this setting and currently does not support HTTPS. Make sure the
endpoint belongs to the Core you manage. The TUI does not check this.

1. If Mihomo is missing, run `mihomo-tui core download` to install it at `core-path`.
2. Open `mihomo-tui` and go to **Manage → Profiles**. Add a Profile from a URL or local
   file, optionally bind Overrides, then preview and apply it. This writes the
   configuration to `config-path`.
3. Start Mihomo from **Manage → Service**. It keeps running after you exit the TUI.

Press `?` in the main view to see the shortcuts.

For a systemd service, use the `mode: service` example in
[.config/config.yaml](./.config/config.yaml) and run `mihomo-tui core install`.

### Uninstall

Run `mihomo-tui core uninstall` to stop a managed Direct process or stop, disable and
remove the managed systemd unit. In a terminal, you can then remove Core management
files such as trust records, logs and the applied Profile marker. A second prompt
covers the Mihomo configuration, **all contents of the data directory** and the
Mihomo executable together. Review the listed paths before answering `y`.

Run `mihomo-tui uninstall` for the same Core cleanup plus separate prompts for
Profiles and Overrides, TUI configuration and logs, and the running TUI executable.
Use `--config` to select the TUI configuration. If it cannot be read, cleanup skips
the configured Core and log paths. The Direct lock file stays in place to keep
concurrent operations synchronized.

Press Enter to keep a group. Without a terminal, both commands skip optional file
removal. Only the system service uninstall can request sudo. For packages installed
by a package manager, keep the executables and uninstall them through that manager.

## Acknowledgments

Big thanks to the following projects:

- [ratatui](https://github.com/ratatui/ratatui)
- [metacubexd](https://github.com/MetaCubeX/metacubexd) - ui design
- [yozefu](https://github.com/MAIF/yozefu) - application pattern inspiration
- [btop](https://github.com/aristocratos/btop) - keyboard inspiration

## Contribution

Contributions, issues and pull requests are welcome!

### Code style

```bash
cargo fmt-style
cargo fmt-check
cargo clippy-strict
```
