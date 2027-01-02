## 0.7.0 - 2027-01-02

### Breaking Changes

- **Provider tabs are no longer valid startup tabs.** The TUI will fail to start if `ui.startup-tab` still names a provider tab. Replace `ProxyProviders` or `Pxy-Pr` with `Proxies`, and `RuleProviders` or `R-Pr` with `Rules`. Press `Tab` or `Shift+Tab` within either tab to switch views.
- **Saved runtime preferences reset on upgrade.** Schema v2 does not migrate v1 settings. With `runtime-config` enabled, the TUI backs up the old file (e.g. `config.runtime.yaml.v1.bak-<timestamp>`) and starts with your main configuration and defaults. Reapply any preferences you want to keep.

### Features

- **Manage**
  - Add Profiles from URLs or local files, refresh their contents, and bind reusable Overrides in the order you want them applied.
  - On Linux, configure `manage` to run Mihomo directly or as a systemd service. Open the TUI even when the Core is offline, then start, stop, or restart it from **Manage → Service**.
  - Preview the merged configuration with your API settings. On Linux, applying a Profile validates the configuration, writes it to disk, and reloads a running Core. The TUI tracks the applied Profile and skips unchanged configurations.
  - Warn in the preview when the API listens on all interfaces without a secret.
- **CLI**
  - On Linux and macOS, download and verify Mihomo releases with `mihomo-tui core download`. Configure optional mirrors with `github-mirrors`.
  - On Linux, use `mihomo-tui core` to install a systemd service, check Core status, or start, stop, and restart Mihomo.
  - Use `mihomo-tui core uninstall` for the managed Core or `mihomo-tui uninstall` to also remove the TUI. Both commands offer optional file cleanup.
  - Use `mihomo-tui update` for self-updates. The `--update` flag is deprecated.
- **Configuration schemas** for desktop and Android are available as release assets. Use `config.schema.json` or `config.android.schema.json` for editor validation and completion.

### Improvements

- Cycle through top-level tabs with `]` or `Ctrl+Tab` to move forward and `[` or `Ctrl+Shift+Tab` to move backward. ([#48](https://github.com/potoo0/mihomo-tui/issues/48))
- Show the active sort order in proxy and proxy provider detail titles.
- Scroll horizontally in connection details and proxy JSON previews.
- Press `s` in Logs to select the `silent` level.
- Support commands with arguments in `$EDITOR`, such as `code --wait`.
- Preserve saved settings for unopened views when updating the runtime configuration.

## 0.6.1 - 2026-11-14

### Features

- **Proxy**: Press `i` in the proxy list, proxy detail, or proxy provider detail view to inspect the selected proxy as formatted JSON.

### Bug Fixes

- **UI**: Use theme-aware foreground colors for proxy and provider titles, provider usage bars, and available update entries to remain readable on light terminal themes.

## 0.6.0 - 2026-10-31

### Features

- **Language**
  - Add English and Simplified Chinese interface localization, including dialogs, Help, shortcut hints, and table headers.
  - Add a header language indicator and a language selector opened with `L` from the main view. Apply language changes immediately and save the selection when `runtime-config` is enabled.
  - Add `ui.language: en | zh-CN` configuration for the startup language; English remains the default, and a saved runtime language takes precedence.
- **Filter**: Localize available-field hints and accept the current interface language's column titles as field aliases. English field identifiers remain valid in every language. Filter patterns are preserved when switching languages; localized aliases only match while their language is active.

### Bug Fixes

- **Tabs**: Deliver language changes and shutdown signals to idle tabs so cached filters update and pending work is finalized on exit or tab cleanup.

### Refactors

- **Shortcuts**: Rebuild hints with translatable fragments and per-fragment compact forms for narrow layouts.
- **UI**: Centralize shared symbols and derive pane headers from tab labels.

### Chores

- Bump dependency versions.
- **Android**: Remove the `reqwest` version pin and use bundled WebPKI root certificates for Mihomo and GitHub HTTP clients, including self-update, to support newer `reqwest` versions. See [seanmonstar/reqwest#2966](https://github.com/seanmonstar/reqwest/issues/2966) for the upstream platform verifier initialization issue.

## 0.5.3 - 2026-10-08

### Features

- **Config**: Add `runtime-config` to control loading and saving runtime UI/proxy settings, enabled by default. Override it for the current launch with `--runtime-config [true|false]`; using the flag without a value enables it, while omitting the flag follows the main config. When disabled, changes apply only to the current session and existing runtime files are preserved.

## 0.5.2 - 2026-10-06

### Features

- **Help**: Style the popup, highlight shortcut keys, and support horizontal scrolling for long lines.
- **Proxy Detail / Proxy Provider Detail**: Adjust card width with `-` / `+`. Set each view's width with `ui.proxy-detail.card-width` or `ui.proxy-provider-detail.card-width`; interactive changes persist in the runtime config.

### Bug Fixes

- **Shortcuts**: Show footer hints for the active popup or dialog instead of the main view.
- **Help**: Make `q` close Help without quitting the program.
- **Proxy Settings**: Allow typing `q` in the input field.

## 0.5.1 - 2026-10-04

### Features

- **Shortcuts**: Add `h` / `l` to switch sort columns in Connections and scroll horizontally in Logs.

### Bug Fixes

- **Shortcuts**: Move Help from `h` to `?`, restoring `h` navigation in Proxies and ProxyProviders.
- **Help**: Make `q` quit the program when Help is open.

## 0.5.0 - 2026-10-03

### Features

- **Rendering**: Render on demand in response to user input and asynchronous UI updates.
- **Config**
  - Add `ui.startup-tab` to choose the initial tab on launch.
  - Apply runtime connection settings by field, preserving values from the main config for omitted fields and allowing empty column widths and source IP aliases to clear them.

### Bug Fixes

- **API**: Add TCP keepalive and connection timeouts for WebSocket streams, and request timeouts for HTTP APIs.

## 0.4.5 - 2026-07-19

### Features

- **API**
  - Support connecting to Mihomo through Unix sockets and Windows named pipes.
- **Connections**
  - Add adjustable column widths with `-` / `+` shortcuts.
  - Support loading and persisting custom connection column widths.

### Bug Fixes

- **Proxy Detail**: Resolve and display nodes sourced from proxy providers in group details.
- **Latency**: Avoid a panic when rendering latency quality statistics with no samples.

## 0.4.4 - 2026-06-27

### Features

- **Filter**
  - Add field-scoped filter expressions for filterable views, for example `type:tcp` or `host:'google`.
  - Show available filter fields as the filter input placeholder.
- **Layout**
  - Improve narrow terminal layout support.
  - Add compact shortcut hints and adjust table/header rendering for constrained widths.
- **DNS**
  - Add focused shortcut hints in the DNS query dialog.
  - Support horizontal scrolling for long answer data.

### Refactors

- **Logs**
  - Improve live log update efficiency.

## 0.4.3 - 2026-06-13

### Features

- **Connections**
  - Add **Connections Settings** for configuring visible columns and source IP aliases, with support for loading settings from the config file.
  - Add more optional columns, including `Type`, `Process`, and `ConnectTime`.
  - Add source IP aliases for connection display.
- **Config**
  - Persist runtime UI settings in a sidecar runtime configuration file.
  - Add `mihomo-repo` configuration for checking mihomo core releases.
  - Add DNS query dialog from the config view.
- **Updates**
  - Add GitHub release update markers in the header.
  - Add update flow for both `mihomo-tui` and mihomo core releases.
- **API**
  - Reconnect websocket streams automatically after disconnects.

### Bug Fixes

- **Connections**: Keep the leading max-width column visible when rendering narrow tables.
- **Android**: Pin `reqwest` to avoid a rustls certificate verifier panic.

### Refactors

- Introduce reusable table column definitions.
- Share `KeyOutcome` across key handlers.
- Compact navigation shortcut hints.

### Chores

- Add manual build workflow.
- Replace `serde_yaml_ng` with `yaml_serde`.
- Bump dependency versions.

## 0.4.2 - 2026-05-24

### Bug Fixes

- **Proxy Detail**: Use the group delay endpoint when testing nested proxy groups.

## 0.4.1 - 2026-05-23

### Features

- **Config**
  - Load default proxy settings from the config file
- **Connections**
  - Add `T` to batch terminate active connections in the current filtered view.
- **Proxy**
  - Add configurable automatic connection termination after switching a proxy.

### Refactors

- Rename streaming API helpers to make stream-based methods explicit.
- Show `s` / `S` sort shortcut variants in **Proxy Detail** and **Proxy Provider Detail**.

## 0.4.0 - 2026-05-17

### Features

- **Config**
  - Add configurable buffer sizes for **Overview**, **Connections**, and **Logs**.
  - Add optional initial sort settings for **Connections**, **Proxy Detail**, and **Proxy Provider Detail**.
- **Shortcuts**
  - **Proxy Detail** / **Proxy Provider Detail**:
    - `s` to switch sort by: none, latency, name
    - `S` to toggle the sort direction

### Chores

- Add Android `aarch64-linux-android` release target and enable manual release workflow runs.
- Make local API tests opt-in behind the `local-api-test` feature and add a CI test job.
- Replace `vergen-gix` with `vergen-gitcl` to reduce vulnerable dependencies.

## 0.3.4 - 2026-04-14

### Features

- **Shortcuts**:
  - Add `Ctrl+l` to immediately clear all idle components.
  - **Proxy Detail**:
    - Add `[` / `]` for hierarchical proxy group navigation.
    - Add `c` to focus the currently selected proxy.
- **API**: Improved error reporting by including the response body in API error messages.

### Bug Fixes

- **Proxies**: Fixed a bug where failing latency tests could cause an infinite "testing" status.
- **Proxy Provider**: Fixed vertical navigation issues.

### Refactors

- Renamed `OverlayComponent` to `MsgBoxComponent`.
- Renamed `SearchComponent` to `FilterComponent`.
- Introduced `store` modules for component state management.
- Switched to explicit `tokio-console` feature flag for console-subscriber logic.

### Chores

- Integrated `rust-cache` into the Clippy lint workflow.
- Refined `tokio` features to reduce compile times.
- Bump dependency versions.

## 0.3.3 - 2026-03-28

### Features

- **Filter**: Replace `fuzzy_matcher` with `nucleo_matcher` for improved matching functionality. Syntax:
  - `str`: fuzzy match for `str`
  - `^str`: match if the value starts with `str`
  - `str$`: match if the value ends with `str`
  - `^str$`: match exactly `str`
  - `'str`: match if the value contains substring `str`
  - `!<pattern>`: negate the match of `<pattern>`, examples: `!^str`, `!'str`

### Bug Fixes

- **Connections**: Replace `HashMap` with `IndexMap` for stable history order.

### Chores

- Bump dependency versions.

## 0.3.2 - 2026-03-20

### Bug Fixes

- Fix integer underflow in UI component rendering.

### Chores

- Update Rust dependencies to newer minor versions.

## 0.3.1 - 2026-01-29

### Features

- **Filter**: Add `Ctrl+y` shortcut to yank the last deleted word.

### Refactors

- Improve readability of RFC3339Nano datetime in UI rendering.
- Make log level resolution order explicit.
- Improve Help component layout for better clarity and spacing.

### Chores

- Upgrade **ratatui** to `0.30.0` and adapt codebase to API changes.
- Bump dependency versions.

## 0.3.0 - 2026-01-22

### Features

- **Rules**
  - Support toggling rule disabled state (requires Meta ≥ v1.19.19).
  - Display rule hit statistics (requires Meta ≥ v1.19.19).
- **Rule Providers**
- **Config**
  - Edit and apply basic core configuration.
  - Trigger core actions: reload config, restart, flush Fake-IP cache, flush DNS cache, and update GEO database.

### Bug Fixes

- Correct connection chain display order.

### Chores

- Replace `HashMap` with `IndexMap` to preserve ordering where required.
- Add Linux arm64 musl build to release pipeline.
- Enhance error handling with `Action::Error`.
- Improve error logging with more detailed context.
- Reorder shortcut key display for clearer navigation semantics.

## 0.2.2 - 2026-01-06

### Features

- Remember filter pattern across components
- Release for Linux x86_64 musl

## 0.2.1 - 2025-12-17

### Features

- Implement horizontal scrolling for logs component

### Chores

- Fail fast when API server is unavailable.
- Avoid extra view clone when rendering table.

## 0.2.0 - 2025-10-14

### Features

- **Proxy Management**
    - Added proxy list view with latency indicators.
    - Implemented health check and manual switching between proxies.
    - Added proxy provider management, supporting display, health check, and on-demand updates.
- **Connection Capture Mode**
    - Introduced capture mode that continuously records connection data, including those that have already closed.

### Refactors

- Unified **scrolling and navigation logic** across components for consistent behavior.
- Replaced `color_eyre` with **`anyhow`** for simpler error handling and smaller dependency footprint.

### Chores

- Cleaned up unused fields and error handling actions.
- Minor UI adjustments and documentation updates.
- Bump dependency versions.

## 0.1.0 - 2025-09-14

- First release.
