# Calls the completion function the way bash does, once per row, and prints what it answers,
# then `==END`. The first line is the registration. Usage: call.bash <script> <row>...
source "$1"
shift
complete -p placemat
# The characters bash cuts a line at besides blanks and quotes; a run of them is a word.
breaks=${COMP_WORDBREAKS//[$' \t\n\"\'']/}
for row; do
    COMP_WORDS=()
    read -r -a blanks <<< "$row"
    for part in "${blanks[@]}"; do
        while [[ -n $part ]]; do
            piece=${part%%["$breaks"]*}
            [[ -z $piece ]] && piece=${part%%[!"$breaks"]*}
            COMP_WORDS+=("$piece")
            part=${part#"$piece"}
        done
    done
    [[ $row == *' ' ]] && COMP_WORDS+=('')
    COMP_CWORD=$((${#COMP_WORDS[@]} - 1))
    COMP_LINE=$row
    COMP_POINT=${#row}
    # The caller's field separator is whatever the user set; $CALL_IFS stands in for it.
    [[ -n ${CALL_IFS-} ]] && IFS=$CALL_IFS
    _placemat placemat "${COMP_WORDS[COMP_CWORD]}" "${COMP_WORDS[COMP_CWORD - 1]}"
    IFS=$' \t\n'
    ((${#COMPREPLY[@]})) && printf '%s\n' "${COMPREPLY[@]}"
    echo '==END'
done
