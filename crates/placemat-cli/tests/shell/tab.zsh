# Types each row into an interactive shell on a pty, presses TAB, then the key the set-up file
# binds to end a row, and waits for that key's marker. Usage: tab.zsh <shell command> <set-up> <row>...
zmodload zsh/zpty
typeset inner=$1 setup=$2 row junk
integer n=0
shift 2
zpty tab $inner
zpty -w tab "source ${(q)setup}"
for row; do
  (( n++ ))
  zpty -w -n tab "$row"$'\t\x18e'
  zpty -r tab junk "*@@done${n}@@*" || { print -u2 "row $n: the shell ended early"; exit 1 }
done
# Leave the shell and read until it has gone, so no process outlives this script.
zpty -w tab exit
zpty -r tab junk '*@@gone@@*'
zpty -d tab
