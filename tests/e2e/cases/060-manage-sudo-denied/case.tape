# wrong sudo password three times: the service stays inactive
Source ../../lib/header.tape

Type "tui"
Enter
Wait+Screen@10s "/Core unreachable/"
Enter
Type "s"
Wait+Screen "/password for tester:/"
Type "wrong"
Enter
# sudo flushes typeahead before every prompt, so wait for the Nth prompt itself: once it
# is on screen the flush has happened and the next password is actually read.
Wait+Screen "/password for tester:[\s\S]*password for tester:/"
Type "wrong"
Enter
Wait+Screen "/password for tester:[\s\S]*password for tester:[\s\S]*password for tester:/"
Type "wrong"
Enter
Wait+Screen@10s "/sudo authentication failed/"
# The terminal should be back in TUI mode after authentication fails.
Tab
Wait+Screen "Empty"
Shift+Tab
Wait+Screen "Data directory"
q
Wait+Prompt
# Cancelling sudo must leave the unit installed and skip every cleanup prompt.
Type "clear"
Enter
Wait+Prompt
Type "tui core uninstall; echo $? > cancel.status"
Enter
Wait+Screen@10s "password for tester:"
Ctrl+c
Wait+Screen@10s "Uninstall interrupted."
Wait+Screen "Remaining files:"
Wait+Screen "/etc/systemd/system/mihomo-tui-e2e.service"
Wait+Prompt
AssertAbsent "Remove Mihomo configuration"
# The unit stays installed and inactive; check.sh asserts the state.
Screenshot final.png
State final.state.json
