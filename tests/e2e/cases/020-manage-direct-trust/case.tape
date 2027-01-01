# trust prompt for an executable outside the home directory; SAFE_PATHS for a config outside the data dir
Source ../../lib/header.tape

Type "tui"
Enter
Wait+Screen@10s "/Core unreachable/"
Enter
# Apply while stopped, so the Core has a configuration to start with. The Apply validates
# the configuration with the Core executable, so the trust prompt comes here first.
Tab
Wait+Screen "/Name: Minimal/"
Enter
Wait+Screen "/Configuration preview/"
Wait+Screen "/secret: e2e-secret/"
Enter
# Declining cancels the Apply; nothing is written and the preview stays.
Wait+Screen "/Trust Mihomo executable/"
Type "n"
# The dialog closes and the Apply's progress line goes with it: nothing was applied.
AssertAbsent "Trust Mihomo executable"
AssertAbsent "Validate → Write → Reload"
Enter
Wait+Screen "/Trust Mihomo executable/"
Type "y"
Wait+Screen "/Profile applied/"
q
Wait+Screen "● Minimal"
Wait+Screen "Configuration: Applied"
# A new TUI must recover the Profile marker and start without another trust prompt.
q
Wait+Prompt
Type "tui"
Enter
Wait+Screen@10s "Core unreachable"
Enter
Wait+Screen "/Profile\s+Minimal · applied /"
Tab
Wait+Screen "● Minimal"
Wait+Screen "Configuration: Applied"
Shift+Tab
# The accepted executable is trusted now, so Start goes straight to Running. The TUI sets
# SAFE_PATHS to the configuration's directory for the reload below.
Type "s"
Wait+Screen@10s "/Running \(PID \d+\)/"
Tab
Enter
Wait+Screen "/Configuration preview/"
Wait+Screen "/secret: e2e-secret/"
Enter
Wait+Screen "Already applied · No changes"
q
Wait+Screen "/Name: Minimal/"
# Refresh from the changed source so Apply must write and reload the running Core.
Type "u"
Wait+Screen "/Updated/"
Wait+Screen "Configuration: Applied · profile changed or unavailable"
Shift+Tab
Wait+Screen "/Profile\s+Minimal · profile changed or unavailable/"
Tab
Wait+Screen "Name: Minimal"
Enter
Wait+Screen "/Configuration preview/"
Wait+Screen "log-level: warning"
Enter
Wait+Screen "/✓ Validate → ✓ Write → ✓ Reload/"
Wait+Screen "/Profile applied/"
q
Wait+Screen "● Minimal"
Wait+Screen "Configuration: Applied"
AssertAbsent "profile changed or unavailable"
Shift+Tab
Wait+Screen "/Profile\s+Minimal · applied /"
AssertAbsent "profile changed or unavailable"
q
Wait+Prompt
Hide
# Capture the live configuration before stopping or restarting the Core.
Type "curl -fsS -m 5 -H 'Authorization: Bearer e2e-secret' http://127.0.0.1:19096/configs >live.json"
Enter
Wait+Prompt
Type "tr '\\0' '\\n' </proc/$(pgrep -u tester -x mihomo)/environ | grep ^SAFE_PATHS="
Enter
Wait+Screen "SAFE_PATHS=/work/020-manage-direct-trust/etc"
Wait+Prompt
Type "tui core stop"
Enter
Wait+Screen "/Mihomo: Stopped/"
Wait+Prompt
Show
Screenshot final.png
State final.state.json
