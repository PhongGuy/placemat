# fish completion for placemat: boards and directories where a path goes, words elsewhere.
# Save it as ~/.config/fish/completions/placemat.fish.

# Walks the words before the cursor and prints what the word under it is, then whether `--`
# has been typed, then the kind of value a flag wants there or `none`.
function __placemat_slot
    set -l words (commandline -opc)
    set -e words[1]
    set -l slot top
    set -l literal no
    set -l want none
    for word in $words
        # The word after a flag that takes a value is that value, whatever it starts with.
        if test $want != none
            set want none
            continue
        end
        if test $literal = no; and string match -q -- '-*' "$word"
            if string match -q -- -- "$word"
                set literal yes
                test $slot = top; and set slot path
            else if contains -- $slot board exported
                switch "$word"
                    case -f --format
                        set want format
                    case -o --output
                        set want output
                    case --scale
                        set want scale
                end
            else if not contains -- $slot root rooted
                set slot none
            end
            continue
        end
        switch "$slot:$word"
            case top:open
                set slot path
            case top:completions
                set slot shell
            case top:export
                set slot board
            case top:mcp
                set slot root
            case top:help
                set slot topic
            case 'board:*'
                set slot exported
            case 'root:*'
                set slot rooted
            case '*'
                set slot none
        end
    end
    echo $slot
    echo $literal
    echo $want
end

# True when the word under the cursor is one of the given kinds, such as `word:path`,
# `flag:top` or `value:format`. A word that starts with a dash is a flag until `--` has been
# typed, unless a flag before it wants a value.
function __placemat_at
    set -l state (__placemat_slot)
    if test $state[3] != none
        contains -- value:$state[3] $argv
        return
    end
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

# The same, kept to directories, for the folder `mcp` serves.
function __placemat_folders
    set -l token (commandline -ct)
    complete -C "__fish_command_without_completions $token" | string match -r -- '.*/$'
end

# The same, kept to images and directories, for the output of an export.
function __placemat_images
    set -l token (commandline -ct)
    complete -C "__fish_command_without_completions $token" | string match -r -- '.*(?:\.svg|\.png|/)$'
end

complete -c placemat -f
complete -c placemat -n '__placemat_at flag:top' -s V -l version -d 'Print version'
complete -c placemat -n '__placemat_at flag:top flag:path flag:shell flag:board flag:exported flag:root flag:rooted' -s h -l help -d 'Print help'
complete -c placemat -n '__placemat_at flag:board flag:exported' -s f -l format -d 'Image format'
complete -c placemat -n '__placemat_at flag:board flag:exported' -s o -l output -d 'Output file'
complete -c placemat -n '__placemat_at flag:board flag:exported' -l scale -d 'PNG scale'
complete -c placemat -n '__placemat_at flag:root flag:rooted' -l read-only -d 'Only read the boards'
complete -c placemat -n '__placemat_at word:top word:topic' -a '@SUBCOMMANDS@'
complete -c placemat -n '__placemat_at word:shell' -a '@SHELLS@'
complete -c placemat -n '__placemat_at word:top word:path word:board' -a '(__placemat_paths)'
complete -c placemat -n '__placemat_at word:root' -a '(__placemat_folders)'
complete -c placemat -n '__placemat_at value:format' -a 'svg png'
complete -c placemat -n '__placemat_at value:scale' -a '1 2'
complete -c placemat -n '__placemat_at value:output' -a '(__placemat_images)'
