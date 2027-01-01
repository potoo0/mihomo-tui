# Direct uninstall, piped answers, separate cleanup groups and removal of a private TUI copy
Source ../../lib/header.tape

Type "tui core start"
Enter
Wait+Screen@10s "Mihomo: Running"
Wait+Prompt
# A pipe cannot approve optional cleanup.
Type "printf 'y\ny\n' | tui core uninstall"
Enter
Wait+Screen@10s "Mihomo stopped"
Wait+Prompt
AssertAbsent "Remove Core management files?"
Type "test -f $XDG_DATA_HOME/mihomo-tui/direct/trusted.json && touch kept-trust"
Enter
Wait+Prompt

Type "tui core start"
Enter
Wait+Prompt@10s
Type "tui core uninstall"
Enter
Wait+Screen@10s "Remove Core management files?"
Type "y"
Enter
Wait+Screen "Remove Mihomo configuration, data directory and executable?"
Enter
Wait+Prompt
Type "test -f mihomo/config.yaml && test -x ~/.local/bin/mihomo && touch kept-core"
Enter
Wait+Prompt

# Decline the Core files, then interrupt at Profiles without pressing Enter.
Type "clear"
Enter
Wait+Prompt
Type "./local-tui --config tui.yaml uninstall; echo $? > cancel.status"
Enter
Wait+Screen "Remove Mihomo configuration, data directory and executable?"
Type "n"
Enter
Wait+Screen "Remove all Profiles and Overrides?"
Ctrl+c
Wait+Screen "Uninstall interrupted."
Wait+Screen "Retained:"
Wait+Screen "Remaining files:"
Wait+Screen "3 retained, 6 remaining, 0 failed"
Wait+Prompt
AssertAbsent "Remove mihomo-tui configuration and logs?"

# The management state is gone. Answer yes once for all three Mihomo paths.
Type "clear"
Enter
Wait+Prompt
Type "./local-tui --config tui.yaml uninstall"
Enter
Wait+Screen "Remove Mihomo configuration, data directory and executable?"
Type "y"
Enter
Wait+Screen "Remove all Profiles and Overrides?"
Type "y"
Enter
Wait+Screen "Remove mihomo-tui configuration and logs?"
Type "y"
Enter
Wait+Screen "Remove the mihomo-tui executable?"
Type "y"
Enter
Wait+Screen "0 failed"
Wait+Prompt
Screenshot final.png
State final.state.json
