# Shared header. Every case tape starts with:
#   Source ../../lib/header.tape
# Width and Height are the pixel canvas; Resize fixes the cell count (betamax >= 0.7).
Set Shell "bash"
Set Width 1500
Set Height 900
Set Theme "Catppuccin Mocha"
Set FontFamily "Maple Mono Normal NL NF CN"
Set FontSize 14
# Tests need no typing rhythm; this only shortens long shell commands.
Set TypingSpeed 0ms
# Waits are capped by what they wait for: UI reactions take the 5s default; systemd, sudo and
# process operations get @10s in the tape; the download case allows @120s.
Set WaitTimeout 5s
Resize 120 40
