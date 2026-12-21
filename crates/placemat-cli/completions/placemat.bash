# bash completion for placemat: boards and directories where a path goes, words elsewhere.
# Needs bash 4 or newer. Source it, or save it as "placemat" in a bash-completion directory.

# An older bash lacks these builtins; there nothing is registered, so no TAB ends in an error.
if [[ $(type -t mapfile) != builtin || $(type -t compopt) != builtin ]]; then
    return 0 2>/dev/null || exit 0
fi

_placemat() {
    # $2 is the word up to the cursor. IFS is the user's, so it is set for the word lists.
    local cur=$2 slot=top literal= want= glued= word words= i IFS=$' \t\n'
    COMPREPLY=()
    # Walk the words before the cursor to learn what the word under it is.
    for ((i = 1; i < COMP_CWORD; i++)); do
        word=${COMP_WORDS[i]}
        # bash cuts a word at `=`. After a flag that takes a value, the `=` and the word after
        # it are that value; anywhere else they are the rest of the word before.
        if [[ $word == = ]]; then
            [[ -n $want ]] || glued=1
            continue
        fi
        if [[ -n $want || -n $glued ]]; then
            want= glued=
            continue
        fi
        if [[ -z $literal && $word == -* ]]; then
            if [[ $word == -- ]]; then
                literal=1
                [[ $slot == top ]] && slot=path
            elif [[ $slot == board || $slot == exported ]]; then
                case $word in
                    -f | --format) want=format ;;
                    -o | --output) want=output ;;
                    --scale) want=scale ;;
                esac
            elif [[ $slot != root && $slot != rooted ]]; then
                slot=none
            fi
            continue
        fi
        case $slot:$word in
            top:open) slot=path ;;
            top:completions) slot=shell ;;
            top:export) slot=board ;;
            top:mcp) slot=root ;;
            top:help) slot=topic ;;
            board:*) slot=exported ;;
            root:*) slot=rooted ;;
            *) slot=none ;;
        esac
    done
    # The word after a flag that takes a value is that value, whatever it starts with.
    if [[ -n $want ]]; then
        case $want in
            format) words='svg png' ;;
            scale) words='1 2' ;;
        esac
        mapfile -t COMPREPLY < <(compgen -W "$words" -- "$cur")
        if [[ $want == output ]]; then
            compopt -o filenames 2>/dev/null
            mapfile -t COMPREPLY < <(
                compgen -f -X '!*.svg' -- "$cur"
                compgen -f -X '!*.png' -- "$cur"
                compgen -d -X '*.[sp][vn]g' -- "$cur"
            )
        fi
        return
    fi
    # A word that starts with a dash is a flag until `--` has been typed.
    if [[ -z $literal && $cur == -* ]]; then
        case $slot in
            top) words='-h --help -V --version' ;;
            path | shell) words='-h --help' ;;
            board | exported) words='-f --format -o --output --scale -h --help' ;;
            root | rooted) words='--read-only -h --help' ;;
        esac
        mapfile -t COMPREPLY < <(compgen -W "$words" -- "$cur")
        return
    fi
    case $slot in
        top | topic) words='@SUBCOMMANDS@' ;;
        shell) words='@SHELLS@' ;;
    esac
    mapfile -t COMPREPLY < <(compgen -W "$words" -- "$cur")
    if [[ $slot == top || $slot == path || $slot == board ]]; then
        # Boards and directories only; `filenames` has bash quote the names and add the slash.
        compopt -o filenames 2>/dev/null
        mapfile -t -O "${#COMPREPLY[@]}" COMPREPLY < <(
            compgen -f -X '!*.board' -- "$cur"
            compgen -d -X '*.board' -- "$cur"
        )
    elif [[ $slot == root ]]; then
        compopt -o filenames 2>/dev/null
        mapfile -t COMPREPLY < <(compgen -d -- "$cur")
    fi
}

complete -F _placemat placemat
