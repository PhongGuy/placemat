# Loads the completion, from $COMPLETION_DIR on fpath or by sourcing $SCRIPT, and writes every
# match a TAB adds to $OUT, then the line and `==END` when the end-of-row key is pressed.
[[ -n $COMPLETION_DIR ]] && fpath=($COMPLETION_DIR $fpath)
autoload -U compinit
compinit -u -D
if [[ -n $SCRIPT ]]; then
  source $SCRIPT || print -r -- "sourcing failed: $?" >> $OUT
  # A sourced script must leave none of its working names behind.
  for __name in slot literal want word ret subcommands shells; do
    [[ -v $__name ]] && print -r -- "leaked: $__name" >> $OUT
  done
fi
compadd() {
  local -a __matches
  local __before=$compstate[nmatches] __status
  builtin compadd "$@"
  __status=$?
  # Calls that only ask what would match add nothing and are left out.
  if (( compstate[nmatches] > __before )); then
    builtin compadd -O __matches "$@"
    print -rl -- "${(@Q)__matches}" >> $OUT
  fi
  return __status
}
integer __row=0
__end() {
  print -rl -- "==LINE $BUFFER" '==END' >> $OUT
  BUFFER=
  (( __row++ ))
  # The marker is spelled in two halves so the echo of this file's name never matches it.
  print -n -- "@@do""ne${__row}@@"
}
zle -N __end
bindkey '^Xe' __end
