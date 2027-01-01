# Manage E2E tests

One container per case under `cases/`, driven by a betamax tape against the real TUI, the
real Mihomo and the real `sudo`. Nothing here runs under `cargo test`, and `tests/e2e/`
must contain no `.rs` files.

## Running

```
tests/e2e/run.sh                        # every case; 4 run at a time, printed in case order
tests/e2e/run.sh --list                 # directory name = selection key, first tape comment
tests/e2e/run.sh 010                    # substring of the directory name; ^ and $ anchor it
tests/e2e/run.sh 'manage-service$'      # 040 only (plain `manage-service` also matches 050)
tests/e2e/run.sh --jobs 1 010           # live output instead of ordered batches
tests/e2e/run.sh --shell 010            # set a case up and open a shell, no tape
tests/e2e/run.sh --root 040             # TUI as root (Privilege::Root); 040 passes both ways
tests/e2e/run.sh --keep | --build | --clean | --validate
```

The runner uses Docker when installed and otherwise selects Podman. Set
`E2E_RUNTIME=podman` or `E2E_RUNTIME=docker` to choose explicitly. `--list` and
`--validate` work without either runtime. `--clean` removes containers labeled
`mihomo-tui.e2e` in the selected runtime and the shared local `_results` directory.

Rootless Podman runs systemd with `--systemd=always` and the capabilities requested by
the Mihomo unit. Use a systemd user session with cgroup v2 delegation for memory limits.
Docker uses `--privileged --cgroupns=host`. `--root` only changes the user inside the container.

Host inputs, checked first and overridable: `TUI_BIN` (musl build, see below),
`MIHOMO_BIN`, `BETAMAX_BIN` (0.7.0), `FONT_DIR` (Maple Mono); defaults live under
`target/` / `target/demo-tools/`. The image `mihomo-tui-e2e` comes from the single
`Dockerfile` (Debian 13, systemd as PID 1, user `tester` with password `true` in the
`sudo` group). `E2E_SKIP_ONLINE=1` skips cases whose `env.sh` sets `E2E_ONLINE=1`.

Build the TUI with `rustup target add x86_64-unknown-linux-musl` then
`cargo build --release --locked --target x86_64-unknown-linux-musl`. Never point the linker
at a distribution `musl-gcc`: its specs force the system musl loader into the binary.

The runner mounts the resolved `TUI_BIN` parent directory read-only at `/opt/tui`.
Choose a directory the container user can traverse and whose contents can be shared.
In a running `--shell` or `--keep` container, quit the TUI, rebuild on the host and run
`tui` again to use the new build. Recreate the container if you replace the directory
itself (for example, with `cargo clean`).

## Case layout

```
cases/040-manage-service/
  case.tape    # required; line 1 is the --list description
  setup.sh     # optional; root, in /work/<case> ($W), before the tape
  check.sh     # optional; root, after the tape; non-zero fails the case
  env.sh       # optional; sourced after lib/env.sh (unset proxies, E2E_ONLINE=1)
```

- `setup.sh`: helpers in `lib/fixtures.sh` (`render`, `seed_profile`, `install_home_core`).
  `render_direct <core> [data-dir] [config-path] [api]` defaults to `$W/mihomo` and
  `config.yaml` inside the chosen data directory. Use `setup_direct` for a trusted Core
  with an initial configuration. All HTTP cases use `http://127.0.0.1:19096` in separate
  network namespaces. Only 030 passes a Unix socket.
  `setup_service [data-dir] [config-path]` defaults to `/var/lib/mihomo` and
  `/etc/mihomo/config.yaml`. Each case handles its own unit setup.
  `case.sh setup` rejects YAML containing `GEOIP,`, `GEOSITE,` or `geosite:`: without the
  databases Mihomo downloads them, the Core has no network, and it exits fatally.
- `check.sh`: helpers in `lib/check.sh` (`expect`, `refuse`, `grep_in`, `grep_out`,
  `text_in`, `expect_no_core`); exit with `$((fail > 0))`. Assert end state here, not in
  the tape, when the tape cannot show it (processes, unit files, `/proc/<pid>/environ`).
- `lib/`: `header.tape` (shared settings), `env.sh` (PATH, XDG dirs under `$W`, proxies that
  keep the TUI's update check offline, `TUI_LOG`), `provision.sh` (root-owned Core at
  `/usr/local/bin/mihomo`, the `tui` wrapper), `case.sh` (setup/tape/check/shell stages).

## Writing tapes

- Start with `Source ../../lib/header.tape`, type `tui`, end with `Screenshot final.png`
  and `State final.state.json` once the TUI has exited. `case.sh` treats a 0-exit betamax
  without `final.state.json` as a tape cut short (Ctrl+C), so every tape must end with it.
- `Wait+Screen` text is literal unless `/regex/`, and `$W` is not expanded: spell paths out.
  Assert on stable text only: PIDs as `\(PID \d+\)`, never temp file names.
- A preview's title shows while the candidate is still loading; wait for its content
  (`/secret: e2e-secret/`, `/not-a-mode/`) before pressing Enter to apply.
- Wait caps: 5s default (`Set WaitTimeout`); `@10s` for systemd, sudo and process steps;
  `@120s` for the download. Immediate UI reactions need no annotation.
- sudo tickets are per tty for 15 minutes: a tape sees at most one password prompt per
  privileged operation, `--root` sees none. sudo flushes typeahead before each prompt, so
  after a wrong password wait for the Nth `[sudo] password for tester:` (count with
  `[\s\S]*`) before typing again. The password `true` doubles as a no-op shell command,
  which lets 040 wait for "prompt or success" and type `true` either way.
- To assert that an action was cancelled, wait for something that disappears at once (a
  dialog title, the Apply's `Validate → Write → Reload` line) with `AssertAbsent`, not for
  a result text that would only appear later.
- `Hide`/`Show` only affect recordings; keep them around shell blocks for consistency.

## Results and failures

`_results/<case>/` (gitignored, reset per run): `run.log` (betamax output, plain text),
`check.log`, `final.png`, `final.state.json`, `betamax-failures/*/report.txt` with the screen
at the failure, and the whole `/work/<case>`. Start with the `×` block in `run.log` or the
`Screen:` section of a failure report; reproduce with `--shell` or `--keep`.

Ctrl+C starts no new cases: with `--jobs 1` the case in progress is reported as
`(interrupted)`, otherwise the running cases finish; the summary counts the rest as not
run. Exit status is non-zero when any case fails.
