# PowerShell completion for placemat: boards and folders where a path goes, words elsewhere.
# Works in Windows PowerShell 5.1 and in PowerShell 7. Load it from your $PROFILE with
#   placemat completions powershell | Out-String | Invoke-Expression

Register-ArgumentCompleter -Native -CommandName placemat -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)

    $subcommands = '@SUBCOMMANDS@' -split ' '
    $shells = '@SHELLS@' -split ' '
    $ordinal = [System.StringComparison]::Ordinal
    $ignoreCase = [System.StringComparison]::OrdinalIgnoreCase
    $result = [System.Management.Automation.CompletionResult]
    $string = [System.Management.Automation.Language.StringConstantExpressionAst]
    $code = [System.Management.Automation.Language.CodeGeneration]

    # Gather the words up to the cursor. The parser cuts 'my dir'\board in two, so elements
    # that touch are pieces of one word.
    $words = @()
    $word = ''
    $pieces = 0
    $constant = $false
    $end = -1
    foreach ($element in @($commandAst.CommandElements | Select-Object -Skip 1)) {
        $extent = $element.Extent
        if ($extent.StartOffset -ge $cursorPosition) { break }
        $constant = $element -is $string
        if ($constant) { $piece = $element.Value } else { $piece = $extent.Text }
        if ($extent.StartOffset -eq $end) {
            $word += $piece
            $pieces += 1
        } else {
            if ($pieces -gt 0) { $words += $word }
            $word = $piece
            $pieces = 1
        }
        $end = $extent.EndOffset
    }
    if ($end -lt $cursorPosition) {
        # The cursor stands after a space: every word is complete and a new one starts here.
        if ($pieces -gt 0) { $words += $word }
        $word = ''
    } elseif ($pieces -gt 1 -or -not $constant) {
        # PowerShell joined or expanded this word itself, and may have put quotes around it.
        # It gives nothing when it could not.
        if (-not $wordToComplete) { return '' }
        $word = $wordToComplete -replace '^([''"])(.*?)\1?\z', '$2'
    }

    # Walk the words before the cursor to learn what the word under it is.
    $slot = 'top'
    $literal = $false
    $want = ''
    foreach ($previous in $words) {
        # The word after a flag that takes a value is that value, whatever it starts with.
        if ($want -ne '') {
            $want = ''
            continue
        }
        if (-not $literal -and $previous.StartsWith('-', $ordinal)) {
            if ($previous -ceq '--') {
                $literal = $true
                if ($slot -eq 'top') { $slot = 'path' }
            } elseif ($slot -eq 'board' -or $slot -eq 'exported') {
                if ($previous -ceq '-f' -or $previous -ceq '--format') { $want = 'format' }
                if ($previous -ceq '-o' -or $previous -ceq '--output') { $want = 'output' }
                if ($previous -ceq '--scale') { $want = 'scale' }
            } elseif ($slot -ne 'root' -and $slot -ne 'rooted') {
                $slot = 'none'
            }
            continue
        }
        if ($slot -eq 'board') {
            $slot = 'exported'
        } elseif ($slot -eq 'root') {
            $slot = 'rooted'
        } else {
            switch -CaseSensitive ("${slot}:$previous") {
                'top:open' { $slot = 'path' }
                'top:completions' { $slot = 'shell' }
                'top:export' { $slot = 'board' }
                'top:mcp' { $slot = 'root' }
                'top:help' { $slot = 'topic' }
                default { $slot = 'none' }
            }
        }
    }

    # Decide what is offered: fixed words, and folders with the files of some extensions.
    $offered = @()
    $kind = 'ParameterValue'
    $paths = $false
    $extensions = @()
    if ($want -eq 'format') {
        $offered = @('svg', 'png')
    } elseif ($want -eq 'scale') {
        $offered = @('1', '2')
    } elseif ($want -eq 'output') {
        $paths = $true
        $extensions = @('.svg', '.png')
    } elseif (-not $literal -and $word.StartsWith('-', $ordinal)) {
        # A word that starts with a dash is a flag until `--` has been typed.
        $kind = 'ParameterName'
        if ($slot -eq 'top') {
            $offered = @('-h', '--help', '-V', '--version')
        } elseif ($slot -eq 'path' -or $slot -eq 'shell') {
            $offered = @('-h', '--help')
        } elseif ($slot -eq 'board' -or $slot -eq 'exported') {
            $offered = @('-f', '--format', '-o', '--output', '--scale', '-h', '--help')
        } elseif ($slot -eq 'root' -or $slot -eq 'rooted') {
            $offered = @('--read-only', '-h', '--help')
        }
    } else {
        if ($slot -eq 'top' -or $slot -eq 'topic') { $offered = $subcommands }
        if ($slot -eq 'shell') { $offered = $shells }
        if ($slot -eq 'top' -or $slot -eq 'path' -or $slot -eq 'board') {
            $paths = $true
            $extensions = @('.board')
        }
        if ($slot -eq 'root') { $paths = $true }
    }

    $results = @()
    foreach ($text in $offered) {
        if ($text.StartsWith($word, $ignoreCase)) {
            $results += $result::new($text, $text, $kind, $text)
        }
    }

    if ($paths) {
        # The folder stays as typed, but ~ is spelled out, since inside quotes it is only a name.
        if ($word -match '^~[/\\]' -and $HOME) { $word = $HOME + $word.Substring(1) }
        $separators = [char[]]@(
            [System.IO.Path]::DirectorySeparatorChar
            [System.IO.Path]::AltDirectorySeparatorChar
        )
        $cut = $word.LastIndexOfAny($separators) + 1
        $folder = $word.Substring(0, $cut)
        $leaf = $word.Substring($cut)
        $place = $folder
        if ($place -eq '') { $place = '.' }
        # A folder that is missing or cannot be read offers nothing.
        $items = @()
        try {
            if (Test-Path -LiteralPath $place -PathType Container -ErrorAction Ignore) {
                # Hidden names are offered once their dot is typed.
                $hidden = $leaf.StartsWith('.', $ordinal)
                $items = @(Get-ChildItem -LiteralPath $place -Force:$hidden -ErrorAction Ignore)
            }
        } catch {
            $items = @()
        }
        foreach ($item in $items) {
            # Other drives, such as Env:, hold things that are not files.
            if ($item -isnot [System.IO.FileSystemInfo]) { continue }
            $name = $item.Name
            $kind = 'ProviderItem'
            $kept = $false
            if ($item -is [System.IO.DirectoryInfo]) {
                $kind = 'ProviderContainer'
                $kept = $true
            }
            foreach ($extension in $extensions) {
                if ($name.EndsWith($extension, $ignoreCase)) { $kept = $true }
            }
            if (-not $kept -or -not $name.StartsWith($leaf, $ignoreCase)) { continue }
            $text = $folder + $name
            if ($text -match '\p{Cc}') { continue }
            # A name goes in bare only when no character of it can mean anything to PowerShell.
            # The rest are single-quoted, where nothing is expanded or run.
            if ($text -cnotmatch '^[\p{L}\p{N}_.:/\\][\p{L}\p{N}_.:/\\-]*\z') {
                $text = "'" + $code::EscapeSingleQuotedStringContent($text) + "'"
            }
            $results += $result::new($text, $name, $kind, $item.FullName)
        }
    }

    # With no result at all PowerShell would offer every file; an empty one stops it.
    if ($results.Count -eq 0) { return '' }
    $results
}
