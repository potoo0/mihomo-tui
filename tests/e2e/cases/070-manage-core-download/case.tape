# core download into the case directory, discarded with it
Source ../../lib/header.tape

Type "tui core download --version v1.19.32 --asset mihomo-linux-amd64-compatible-v1.19.32.gz --output $W/bin/mihomo"
Enter
Wait+Prompt@120s
AssertAbsent "Error:"
Wait+Screen "Mihomo installed at"
Type "tui core status"
Enter
Wait+Screen "/Mihomo: Stopped/"
Wait+Prompt
Screenshot final.png
State final.state.json
