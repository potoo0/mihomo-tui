# failed Direct restart preflight preserves the process, API and record until a successful retry
Source ../../lib/header.tape

Type "tui core start"
Enter
Wait+Screen@10s "/Mihomo: Running \(PID \d+\)/"
Wait+Prompt
Hide
Type "record=$XDG_RUNTIME_DIR/mihomo-tui/direct/process.json; cp $record before.json; pgrep -x mihomo >before.pid"
Enter
Wait+Prompt
Type "mv mihomo/config.yaml saved.yaml"
Enter
Wait+Prompt
Show
Type "tui core restart; echo failed-restart=$?"
Enter
Wait+Screen@10s "does not exist; apply a Profile first"
Wait+Screen "failed-restart=1"
Wait+Prompt
Hide
Type "cp $record failed.json; pgrep -x mihomo >failed.pid"
Enter
Wait+Prompt
Type "curl -fsS -m 5 -H 'Authorization: Bearer e2e-secret' http://127.0.0.1:19096/version >version.json"
Enter
Wait+Prompt
Type "mv saved.yaml mihomo/config.yaml"
Enter
Wait+Prompt
Show
Type "tui core restart; echo retry=$?"
Enter
Wait+Screen@10s "retry=0"
Wait+Prompt
Hide
Type "pgrep -x mihomo >retry.pid"
Enter
Wait+Prompt
Type "tui core stop"
Enter
Wait+Screen@10s "Mihomo: Stopped"
Wait+Prompt
Show
Screenshot final.png
State final.state.json
