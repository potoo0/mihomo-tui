# create a local Profile, preview, rename, apply and delete it without removing its source
Source ../../lib/header.tape

Type "tui"
Enter
Wait+Screen@10s "Core unreachable"
Enter
Tab
Wait+Screen "Empty"
Type "a"
Wait+Screen "Add Profile"
Type "Local"
Tab
Space
Wait+Screen "(*) Local file"
Tab
Type "local.yaml"
Enter
Wait+Screen "MATCH,DIRECT"
Enter
Wait+Screen "Source snapshot: Saved"
Wait+Screen "Name: Local"
Type "e"
Wait+Screen "Edit Profile"
End
Type " renamed"
Tab 2
Enter
Wait+Screen "Name: Local renamed"
Enter
Wait+Screen "Configuration preview"
Wait+Screen "secret: e2e-secret"
Enter
Wait+Screen "Profile applied"
q
Wait+Screen "● Local renamed"
Wait+Screen "Configuration: Applied"
Shift+Tab
Wait+Screen "/Profile\s+Local renamed · applied /"
Tab
Wait+Screen "Name: Local renamed"
Type "d"
Wait+Screen "Delete Profile"
Type "y"
Wait+Screen "Empty"
AssertAbsent "● Local renamed"
Shift+Tab
Wait+Screen "Local renamed · profile deleted"
q
Wait+Prompt
Screenshot final.png
State final.state.json
