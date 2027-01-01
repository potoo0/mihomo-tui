# Direct refuses to control an external Core or overwrite its configuration
Source ../../lib/header.tape

Hide
# Run the real Core as tester outside the Direct backend.
Type "nohup ~/.local/bin/mihomo -d $W/mihomo >external.log 2>&1 & echo $! >external.pid"
Enter
Wait+Prompt
Type "curl -fsS --retry 3 --retry-connrefused -H 'Authorization: Bearer e2e-secret' http://127.0.0.1:19096/version"
Enter
Wait+Screen@10s "version\""
Wait+Prompt
Show
Type "tui"
Enter
Wait+Screen@10s "/Unconfirmed Mihomo process \(PID \d+\)/"
Type "x"
Wait+Screen "outside this Direct backend's control"
Tab
Wait+Screen "Name: Minimal"
Enter
Wait+Screen "log-level: info"
Enter
Wait+Screen "outside this Direct backend's control"
Enter
q
Wait+Screen "Name: Minimal"
q
Wait+Prompt
Hide
Type "for action in start stop restart uninstall; do tui core $action >$action.log 2>&1; echo $? >$action.status; done"
Enter
Wait+Prompt
Show
Screenshot final.png
State final.state.json
