# a TUI without manage exits when the Core is unreachable
Source ../../lib/header.tape

Type "tui; echo exit=$?"
Enter
Wait+Screen@10s "/is unavailable, exiting/"
Wait+Screen "/exit=1/"
Screenshot final.png
State final.state.json
Type "exit 1"
Enter
AssertExit 1
