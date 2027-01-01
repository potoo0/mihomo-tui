# direct mode: no config, apply, start, restart, minimum terminal, invalid profile, CLI
Source ../../lib/header.tape

Type "tui"
Enter
Wait+Screen@10s "/Core unreachable/"
Enter
Wait+Screen "No profile recorded"
# Without a configuration the first Start names the remedy.
Type "s"
Wait+Screen "/does not exist; apply a Profile first/"
Tab
Wait+Screen "/Name: Invalid/"
Down
Wait+Screen "/Name: Minimal/"
Enter
Wait+Screen "/Configuration preview/"
# The title shows while the candidate loads; Enter only applies once the content is there.
Wait+Screen "/secret: e2e-secret/"
Enter
Wait+Screen "/Profile applied/"
q
Wait+Screen "● Minimal"
Wait+Screen "Configuration: Applied"
Shift+Tab
Wait+Screen "/Profile\s+Minimal · applied /"
Wait+Screen "/Data directory/"
Type "s"
Wait+Screen@10s "/Running \(PID \d+\)/"
# The relative data directory is shown resolved, without the `x/..` detour.
Wait+Screen "/\/work\/010-manage-direct\/mihomo/"
State before.state.json
Type "r"
Wait+Screen@10s "/Running \(PID \d+\)/"
# The designed minimum terminal keeps the status line visible.
Resize 80 18
Wait+Screen "/Running \(PID \d+\)/"
Resize 120 40
Wait+Screen "/Running \(PID \d+\)/"
Tab
Type "g"
Wait+Screen "/Name: Invalid/"
Enter
Wait+Screen "/Configuration preview/"
Wait+Screen "/not-a-mode/"
Enter
Wait+Screen "/rejected the configuration/"
Enter
q
Wait+Screen "/Name: Invalid/"
Wait+Screen "● Minimal"
AssertAbsent "● Invalid"
q
Wait+Prompt

# The Core keeps running after the TUI exits; the CLI stops it and refuses service commands.
Hide
Type "tui core status | tee status.after"
Enter
Wait+Screen "/Mihomo: Running \(PID \d+\)/"
Wait+Prompt
Type "tui core stop"
Enter
Wait+Screen "/Mihomo: Stopped/"
Wait+Prompt
Type "tui core install"
Enter
Wait+Screen "/requires manage.mode: service/"
Wait+Prompt
Show
Screenshot final.png
State final.state.json
