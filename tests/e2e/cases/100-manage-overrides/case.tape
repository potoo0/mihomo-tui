# create and reorder conflicting Overrides, then verify the applied result after reopening
Source ../../lib/header.tape

Type "tui"
Enter
Wait+Screen@10s "Core unreachable"
Enter
Type "s"
Wait+Screen@10s "/Running \(PID \d+\)/"
Tab
Wait+Screen "Name: Minimal"
Tab
Wait+Screen "Empty"
# Fields tab, fifth field after Name is log-level.
Type "a"
Wait+Screen "New Override"
Type "Alpha"
Down 5
Space 2
Wait+Screen "warning"
Enter
Wait+Screen "› Alpha"
Type "a"
Wait+Screen "New Override"
Type "Beta"
Down 5
Space 4
Wait+Screen "debug"
Enter
Wait+Screen "› Beta"

Shift+Tab
Wait+Screen "Name: Minimal"
Type "o"
Wait+Screen "Override bindings"
Space 2
Enter
Wait+Screen "Overrides: Alpha → Beta"
Enter
Wait+Screen "Configuration preview"
Wait+Screen "log-level: debug"
q
Wait+Screen "Overrides: Alpha → Beta"
Type "o"
Wait+Screen "Override bindings"
Down
Ctrl+k
Enter
Wait+Screen "Overrides: Beta → Alpha"
Enter
Wait+Screen "Configuration preview"
Wait+Screen "log-level: warning"
Enter
Wait+Screen "✓ Validate → ✓ Write → ✓ Reload"
Wait+Screen "Profile applied"
q
Wait+Screen "Configuration: Applied"
q
Wait+Prompt

Type "tui"
Enter
Wait+Screen@10s "/Profile\s+Minimal · applied /"
Tab
Wait+Screen "Overrides: Beta → Alpha"
Wait+Screen "● Minimal"
Wait+Screen "Configuration: Applied"
AssertAbsent "profile changed or unavailable"
q
Wait+Prompt
Hide
Type "curl -fsS -m 5 -H 'Authorization: Bearer e2e-secret' http://127.0.0.1:19096/configs >live.json"
Enter
Wait+Prompt
Type "tui core stop"
Enter
Wait+Screen@10s "Mihomo: Stopped"
Wait+Prompt
Show
Screenshot final.png
State final.state.json
