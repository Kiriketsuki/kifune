# The kifune demo for charmbracelet/vhs. record.sh runs it on a clean boat
# sandbox with kifune on PATH and a finished `kifune init`. Every command
# runs for real. vhs has no idle limit, so the GIF shows the real wait.

Output demo-vhs.gif

Require kifune
Require jq

Set Shell "bash"
Set FontFamily "JetBrains Mono"
Set FontSize 16
Set LineHeight 1.2
Set Width 1010
Set Height 590
Set Padding 16
Set Theme "Catppuccin Mocha"
Set TypingSpeed 35ms
Set WindowBar Colorful

Hide
Type `export PS1='\[\e[1;32m\]dev@sandbox\[\e[0m\]:\[\e[1;34m\]~\[\e[0m\]$ ' TIMEFORMAT='(took %1Rs)'; cd ~; clear`
Enter
Sleep 500ms
Show

Type "kifune --version"
Sleep 500ms
Enter
Wait@30s /\$\s*$/

Type "# 1. start a throwaway sandbox for one heavy job"
Sleep 500ms
Enter
Type "time kifune up --repo octocat/Hello-World | tee up.json | jq ."
Sleep 500ms
Enter
Wait@300s /\$\s*$/
Sleep 500ms

Type "id=$(jq -r .sandboxId up.json)"
Sleep 500ms
Enter
Wait@30s /\$\s*$/

Type "# 2. run a command on the new sandbox"
Sleep 500ms
Enter
Type "kifune exec $id -- 'ls ~/work/Hello-World'"
Sleep 500ms
Enter
Wait@120s /\$\s*$/
Sleep 500ms

Type "# 3. delete the sandbox, then check that none is left"
Sleep 500ms
Enter
Type "kifune down $id"
Sleep 500ms
Enter
Wait@120s /\$\s*$/
Type "kifune list"
Sleep 500ms
Enter
Wait@60s /\$\s*$/
Sleep 3s
