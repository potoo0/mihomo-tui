# systemd unit: install through sudo, start, protected apply, reload
Source ../../lib/header.tape

# Installing the unit is a CLI step; sudo asks for the password on the bare terminal.
Type "tui core install"
Enter
# As tester sudo prompts; as root (--root) the command succeeds without a prompt. The
# password doubles as a no-op shell command, so the same input serves both.
Wait+Screen@10s "/password for tester:|Service managed by mihomo-tui: true/"
Type "true"
Enter
Wait+Screen@10s "/Service managed by mihomo-tui: true/"
Wait+Screen "Service paths match configuration: true"
Wait+Prompt

Type "tui"
Enter
Wait+Screen@10s "/Core unreachable/"
Enter
Wait+Screen "/Managed by\s+mihomo-tui/"
# sudo's tty ticket from the install still holds, so Start does not prompt again.
Type "s"
Wait+Screen@10s "/Running \(PID \d+\)/"
Tab
Wait+Screen "/Name: Minimal/"
Enter
Wait+Screen "/Configuration preview/"
Wait+Screen "/secret: e2e-secret/"
Enter
# As tester the protected write confirms on the terminal, then goes through the cached
# ticket. As root the write is not protected: the Apply runs at once, `y` is ignored and
# Enter applies once more, which is idempotent.
Wait+Screen@10s "/Apply the previewed configuration\? \[y\/N\]|✓ Validate → ✓ Write → ✓ Reload/"
Type "y"
Enter
Wait+Screen@10s "/✓ Validate → ✓ Write → ✓ Reload/"
Wait+Screen "/Profile applied/"
q
Wait+Screen "/Name: Minimal/"
q
Wait+Prompt

# The service keeps running after the TUI exits; the CLI restarts it through the cached
# sudo ticket. The command returns once systemctl has, so no wait is needed.
Hide
# Capture the live configuration before stopping or restarting the Core.
Type "curl -fsS -m 5 -H 'Authorization: Bearer e2e-secret' http://127.0.0.1:19096/configs >live.json"
Enter
Wait+Prompt
Type "tui core restart"
Enter
Wait+Screen@10s "/Mihomo: Running \(PID \d+\)/"
Wait+Prompt
Show
Screenshot final.png
State final.state.json
