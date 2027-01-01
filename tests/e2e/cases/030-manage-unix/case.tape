# unix-socket API endpoint in direct mode
Source ../../lib/header.tape

Type "tui"
Enter
Wait+Screen@10s "/Core unreachable/"
Enter
Tab
Wait+Screen "/Name: Minimal/"
Enter
Wait+Screen "/Configuration preview/"
Wait+Screen "external-controller-unix: /work/030-manage-unix/run/mihomo.sock"
Enter
Wait+Screen "/Profile applied/"
q
Wait+Screen "/Name: Minimal/"
Shift+Tab
Type "s"
Wait+Screen@10s "/Running \(PID \d+\)/"
# A reload goes through the socket as well.
Tab
Enter
Wait+Screen "/Configuration preview/"
Wait+Screen "external-controller-unix: /work/030-manage-unix/run/mihomo.sock"
Enter
Wait+Screen "Already applied · No changes"
q
Wait+Screen "/Name: Minimal/"
# Refresh from the changed source so Apply must write and reload the running Core.
Type "u"
Wait+Screen "/Updated/"
Enter
Wait+Screen "/Configuration preview/"
Wait+Screen "log-level: warning"
Enter
Wait+Screen "/✓ Validate → ✓ Write → ✓ Reload/"
Wait+Screen "/Profile applied/"
q
Wait+Screen "/Name: Minimal/"
q
Wait+Prompt
# The Core keeps running after the TUI exits; the CLI stops it. Whether the socket still
# answers afterwards is check.sh's job.
Hide
# Capture the live configuration before stopping or restarting the Core.
Type "curl -fsS -m 5 -H 'Authorization: Bearer e2e-secret' --unix-socket $W/run/mihomo.sock http://localhost/configs >live.json"
Enter
Wait+Prompt
Type "tui core stop"
Enter
Wait+Screen "/Mihomo: Stopped/"
Wait+Prompt
Show
Screenshot final.png
State final.state.json
