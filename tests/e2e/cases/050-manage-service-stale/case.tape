# stale unit: the reload is rejected without a restart, then Stop and Uninstall through sudo
Source ../../lib/header.tape

Hide
Type "systemctl show -p ActiveEnterTimestamp --value mihomo-tui-e2e.service > $W/entered.before"
Enter
Wait+Prompt
Show

Type "tui"
Enter
Wait+Screen "/SAFE_PATHS does not cover it/"
Tab
Wait+Screen "/Name: Minimal/"
Enter
Wait+Screen "/Configuration preview/"
Wait+Screen "/secret: e2e-secret/"
Enter
Wait+Screen "/Apply the previewed configuration\? \[y\/N\]/"
Type "y"
Enter
# The protected write is the first privileged operation of this tape, so sudo prompts.
Wait+Screen "/password for tester:/"
Type "true"
Enter
Wait+Screen@10s "/Mihomo could not reload it/"
Enter
# Behind the error popup the Reload step is marked as failed.
Wait+Screen@10s "/× Reload/"
q
Wait+Screen "/Name: Minimal/"
Shift+Tab
Wait+Screen "Minimal · reload pending"
q
Wait+Prompt

# The service is still the one started by setup; record that before stopping it.
Hide
Type "systemctl show -p ActiveEnterTimestamp --value mihomo-tui-e2e.service > $W/entered.after"
Enter
Wait+Prompt
# The tty ticket from the protected write still holds, so neither command prompts.
Type "tui core stop"
Enter
Wait+Screen@10s "/Mihomo: Stopped/"
Wait+Prompt
Type "tui core uninstall"
Enter
Wait+Screen@10s "/Mihomo service uninstalled/"
# Both default answers keep the state and the installation.
Wait+Screen "Remove Core management files?"
Enter
Wait+Screen "Remove Mihomo configuration, data directory and executable?"
Enter
Wait+Prompt
Show
Screenshot final.png
State final.state.json
