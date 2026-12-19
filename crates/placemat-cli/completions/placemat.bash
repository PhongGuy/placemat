# bash completion for placemat: boards and directories where a path goes, words elsewhere.
# Source this file, or save it as "placemat" in a bash-completion directory.

_placemat() {
    local cur=${COMP_WORDS[COMP_CWORD]} slot=top literal= word words= i
    COMPREPLY=()
    # Walk the words before the cursor to learn what the word under it is.
    for ((i = 1; i < COMP_CWORD; i++)); do
        word=${COMP_WORDS[i]}
        if [[ -z $literal && $word == -* ]]; then
            if [[ $word == -- ]]; then
                literal=1
                [[ $slot == top ]] && slot=path
            else
                slot=none
            fi
            continue
        fi
        case $slot:$word in
            top:open) slot=path ;;
            top:completions) slot=shell ;;
            top:help) slot=topic ;;
            *) slot=none ;;
        esac
    done
    # A word that starts with a dash is a flag until `--` has been typed.
    if [[ -z $literal && $cur == -* ]]; then
        case $slot in
            top) words='-h --help -V --version' ;;
            path | shell) words='-h --help' ;;
        esac
        mapfile -t COMPREPLY < <(compgen -W "$words" -- "$cur")
        return
    fi
    case $slot in
        top | topic) words='@SUBCOMMANDS@' ;;
        shell) words='@SHELLS@' ;;
    esac
    mapfile -t COMPREPLY < <(compgen -W "$words" -- "$cur")
    if [[ $slot == top || $slot == path ]]; then
        # Boards and directories only; `filenames` has bash quote the names and add the slash.
        compopt -o filenames 2>/dev/null
        mapfile -t -O "${#COMPREPLY[@]}" COMPREPLY < <(
            compgen -f -X '!*.board' -- "$cur"
            compgen -d -X '*.board' -- "$cur"
        )
    fi
}

complete -F _placemat placemat
