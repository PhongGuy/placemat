# Calls the completion function the way bash does, once per row, and prints what it answers,
# then `==END`. The first line is the registration. Usage: call.bash <script> <row>...
source "$1"
shift
complete -p placemat
for row; do
    read -r -a COMP_WORDS <<< "$row"
    [[ $row == *' ' ]] && COMP_WORDS+=('')
    COMP_CWORD=$((${#COMP_WORDS[@]} - 1))
    COMP_LINE=$row
    COMP_POINT=${#row}
    _placemat placemat "${COMP_WORDS[COMP_CWORD]}" "${COMP_WORDS[COMP_CWORD - 1]}"
    ((${#COMPREPLY[@]})) && printf '%s\n' "${COMPREPLY[@]}"
    echo '==END'
done
