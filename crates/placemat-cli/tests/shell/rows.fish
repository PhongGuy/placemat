# Asks fish what it would offer at the end of each row and prints the candidates, then `==END`.
# Usage: rows.fish <script> <row>...
source $argv[1]
for row in $argv[2..-1]
    complete -C "$row"
    echo ==END
end
