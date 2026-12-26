
[![Built With Ratatui](https://ratatui.rs/built-with-ratatui/badge.svg)](https://ratatui.rs/)

## Features

- Cross-platform support (macOS, Windows, Linux)
- Intuitive keyboard only control
- Real-time traffic and memory monitoring
- Proxy and proxy group management with latency testing
- Connection tracking
- Rule viewer with filtering and toggleable disabled states (meta >= v1.19.19)
- Live log streaming
- Core configuration editor with JSON5 comments and integrated system actions (Reload, Restart, etc.)

[screenshots](./docs/screenshots)

![demo](https://github.com/potoo0/mihomo-tui/releases/download/media-assets/demo.gif)
> Generated with [Betamax](https://github.com/joshka/betamax).
> The terminal font shown in the demo GIF is [Maple Mono](https://github.com/subframe7536/maple-font),
> licensed under the [SIL Open Font License 1.1](https://scripts.sil.org/OFL).

## Limitations

- The tool is designed only to interact with the [API](https://wiki.metacubex.one/api/). It does not manage any actual configuration files.
- The tool keeps only a bounded history; see [.config/config.yaml](./.config/config.yaml) for default buffer sizes.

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
  update  Update mihomo-tui
  core    Manage the local Mihomo Core
  help    Print this message or the help of the given subcommand(s)

Options:
  -c, --config <CONFIG_FILE>
          Path to config file (default: /home/wsl/.config/mihomo-tui/config.yaml). Runtime UI/proxy settings are saved
          to the sidecar file next to it (default: /home/wsl/.config/mihomo-tui/config.runtime.yaml), unless runtime-config is false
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

The header shows `[L] EN` or `[L] 中文` to the left of the version. Press uppercase
`L` from the main view to open the language selector,
use `↑` / `↓` (or `k` / `j`) to select English or 简体中文, and press `Enter`
to apply and close the dialog. Press `Esc` or `q` to cancel. The filled circle marks the active language; the highlighted
row marks the selection. Language changes are saved to the existing runtime sidecar
when `runtime-config` is enabled. With it disabled, changes last for the session.

English remains the default. Set `ui.language` to `zh-CN` in the main YAML configuration
to start in Simplified Chinese, or `en` for English. A saved runtime
language takes precedence. Language selection is a popup, not a navigation tab.
Configuration keys, API values, node names and log content retain their original
form in every language. Filter fields accept the English column identifiers in
every language, plus the localized column titles shown by the current interface
language. Filter patterns are kept across language switches; a pattern using a
localized field alias only matches while that language is active.

See [localization maintenance](docs/localization.md) for the module design and how
to add a language.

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

On Linux, `service` mode reads unit properties over the D-Bus system bus and uses
`systemctl` to install, remove and control the service. `direct` mode needs neither.

Add the Core startup paths to your existing TUI configuration. Relative paths are
resolved from the directory containing this configuration.

```yaml
manage:
  mode: direct
  core-path: /home/you/.local/bin/mihomo
  data-dir: /home/you/.config/mihomo
  config-path: /home/you/.config/mihomo/config.yaml
  log-max-archives: 8
```

Prepare the Mihomo data directory and configuration for the current user. Set
`mihomo-api` to match the controller in that configuration. In Manage → Service,
press `s` to start, `x` to stop, or `r` to restart. On first use, Direct
automatically records a fingerprint for a user-owned executable in the user's
home directory if its path is protected from other users and it has no file
capabilities. Other first uses and changes to the recorded path or fingerprint
require confirmation. Mihomo keeps running after the TUI exits. Linux Direct
uses pidfds to identify the process during Stop.

Each launch archives the previous `mihomo.log` with a UTC timestamp and prunes
older archives. `log-max-archives` defaults to 8 and counts archived logs.
Set it to 0 to keep only the current log.

From a shell, use `mihomo-tui core status`, `mihomo-tui core start`,
`mihomo-tui core stop`, or `mihomo-tui core restart`. They share the TUI's
process and trust records. Use `--config <file>` to select a different TUI
configuration.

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
