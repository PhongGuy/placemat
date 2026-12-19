# Loads the completion from $SCRIPT and writes what a TAB makes it answer to $OUT, then the line
# and `==END` when the end-of-row key is pressed.
source "$SCRIPT"
unset HISTFILE
__probe() {
    _placemat "$@"
    ((${#COMPREPLY[@]})) && printf '%s\n' "${COMPREPLY[@]}" >> "$OUT"
}
complete -F __probe placemat
__row=0
__end() {
    printf '==LINE %s\n==END\n' "$READLINE_LINE" >> "$OUT"
    READLINE_LINE=
    READLINE_POINT=0
    __row=$((__row + 1))
    printf '@@do''ne%s@@' "$__row"
}
bind -x '"\C-xe": __end'
