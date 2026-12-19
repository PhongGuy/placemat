# fish completion for placemat: boards and directories where a path goes, words elsewhere.
# Save it as ~/.config/fish/completions/placemat.fish.

# Walks the words before the cursor and prints what the word under it is, then whether `--`
# has been typed.
function __placemat_slot
    set -l words (commandline -opc)
    set -e words[1]
    set -l slot top
    set -l literal no
    for word in $words
        if test $literal = no; and string match -q -- '-*' "$word"
            if string match -q -- -- "$word"
                set literal yes
                test $slot = top; and set slot path
            else
                set slot none
            end
            continue
        end
        switch "$slot:$word"
            case top:open
                set slot path
            case top:completions
                set slot shell
            case top:help
                set slot topic
            case '*'
                set slot none
        end
    end
    echo $slot
    echo $literal
end

# True when the word under the cursor is one of the given kinds, such as `word:path` or
# `flag:top`. A word that starts with a dash is a flag until `--` has been typed.
function __placemat_at
    set -l state (__placemat_slot)
    set -l token (commandline -ct)
    set -l kind word
    if test $state[2] = no; and string match -q -- '-*' "$token"
        set kind flag
    end
    contains -- $kind:$state[1] $argv
end

# Fish's own file completion for the word under the cursor, kept to boards and directories.
function __placemat_paths
    set -l token (commandline -ct)
    complete -C "__fish_command_without_completions $token" | string match -r -- '.*(?:\.board|/)$'
end

complete -c placemat -f
complete -c placemat -n '__placemat_at flag:top' -s V -l version -d 'Print version'
complete -c placemat -n '__placemat_at flag:top flag:path flag:shell' -s h -l help -d 'Print help'
complete -c placemat -n '__placemat_at word:top word:topic' -a '@SUBCOMMANDS@'
complete -c placemat -n '__placemat_at word:shell' -a '@SHELLS@'
complete -c placemat -n '__placemat_at word:top word:path' -a '(__placemat_paths)'
