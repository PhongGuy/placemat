# Types each row into an interactive shell on a pty, presses TAB, then the key the set-up file
# binds to end a row, and waits for that key's marker. Usage: tab.zsh <shell command> <set-up> <row>...
zmodload zsh/zpty
typeset inner=$1 setup=$2 row back junk
integer n=0
shift 2
zpty tab $inner
zpty -w tab "source ${(q)setup}"
for row; do
  (( n++ ))
  # A `|` in a row is where the cursor stands at the TAB: the rest is typed, then walked back over.
  back=
  [[ $row == *\|* ]] && repeat ${#row#*\|} back+=$'\x02'
  zpty -w -n tab "${row/\|/}$back"$'\t\x18e'
  zpty -r tab junk "*@@done${n}@@*" || { print -u2 "row $n: the shell ended early"; exit 1 }
done
# Leave the shell and read until it has gone, so no process outlives this script. A read that
# waits for a pattern never ends on macOS once the shell is gone, so each one takes what is there.
zpty -w tab exit
while zpty -t tab; do zpty -rt tab junk; done
zpty -d tab
