# Asks PowerShell what it offers at the cursor in each row, the way a Tab asks, and appends the
# answers to a UTF-8 file. Usage: rows.ps1 <instructions> <answers> <placemat> <home>
# An instruction is a verb, a tab and its argument: `load`, `strict`, `cd` or `row`. A row's
# argument is the cursor's offset, a tab and the line.
param([string]$Instructions, [string]$Answers, [string]$Binary, [string]$UserHome)
$ErrorActionPreference = 'Stop'

# PowerShell swallows whatever a completer throws and offers files instead, so the completer
# runs inside a watcher that notes that it was called, with what, and every error it made.
$global:watch = @{
    Inner = $null; Registered = ''; Called = 0; Produced = 0; Strict = $false; Given = ''
    Problems = @()
}

function global:Get-WatchedError($record) {
    if ($record -is [System.Exception]) { $exception = $record } else { $exception = $record.Exception }
    $lines = @()
    while ($null -ne $exception) {
        $lines += $exception.GetType().FullName + ': ' + $exception.Message
        $exception = $exception.InnerException
    }
    if ($record -is [System.Management.Automation.ErrorRecord]) {
        $lines += $record.FullyQualifiedErrorId
        if ($null -ne $record.InvocationInfo) { $lines += $record.InvocationInfo.PositionMessage }
        $lines += $record.ScriptStackTrace
    }
    $lines -join "`n"
}

$watcher = {
    param($wordToComplete, $commandAst, $cursorPosition)
    $ErrorActionPreference = 'Continue'
    $global:watch.Called++
    $elements = foreach ($element in $commandAst.CommandElements) {
        $element.GetType().Name + '[' + $element.Extent.Text + ']'
    }
    $global:watch.Given = "word=[$wordToComplete] cursor=$cursorPosition " + ($elements -join ' ')
    try { $null = $noSuchVariable } catch { $global:watch.Strict = $true }
    $global:Error.Clear()
    try {
        & $global:watch.Inner $wordToComplete $commandAst $cursorPosition |
            ForEach-Object { $global:watch.Produced++; $_ }
    } catch {
        $global:watch.Problems += 'the completer threw: ' + (Get-WatchedError $_)
        $global:Error.Clear()
    }
    foreach ($record in @($global:Error)) {
        $global:watch.Problems += 'the completer reported: ' + (Get-WatchedError $record)
    }
}

# Stands in front of the cmdlet of the same name while a script is loaded.
function Register-ArgumentCompleter {
    param([switch]$Native, [string[]]$CommandName, [scriptblock]$ScriptBlock)
    $global:watch.Inner = $ScriptBlock
    $global:watch.Registered = "native=$Native names=" + ($CommandName -join ',')
    Microsoft.PowerShell.Core\Register-ArgumentCompleter -Native:$Native `
        -CommandName $CommandName -ScriptBlock $watcher
}

# An empty completion is how a completer says "nothing, and no files either". PowerShell
# refuses to build a result from it, and that refusal alone counts as an empty answer.
function Test-Nothing($exception) {
    while ($null -ne $exception) {
        if ($exception -is [System.ArgumentException] -and
            $exception.ParamName -eq 'completionText') { return $true }
        $exception = $exception.InnerException
    }
    $false
}

# Returns its arguments, so a completion can be read back as the command would receive it.
function Get-Argument { $args }

$utf8 = New-Object System.Text.UTF8Encoding $false
function Write-Answer([string[]]$fields) {
    $escaped = foreach ($field in $fields) {
        ([string]$field).Replace('\', '\\').Replace("`t", '\t').Replace("`r", '\r').Replace("`n", '\n')
    }
    [System.IO.File]::AppendAllText($Answers, ($escaped -join "`t") + "`n", $utf8)
}

function Write-Row([int]$cursor, [string]$line) {
    $global:watch.Called = 0
    $global:watch.Produced = 0
    $global:watch.Strict = $false
    $global:watch.Given = ''
    $global:watch.Problems = @()
    $offers = New-Object System.Collections.ArrayList
    try {
        $completion = TabExpansion2 -inputScript $line -cursorColumn $cursor
        foreach ($match in $completion.CompletionMatches) {
            # The one result without a text is PowerShell's own null result.
            $text = $null
            try { $text = $match.CompletionText } catch [System.InvalidOperationException] { }
            if ($null -ne $text) { $null = $offers.Add(@($text, [string]$match.ResultType)) }
        }
    } catch {
        if (-not (Test-Nothing $_.Exception)) {
            $global:watch.Problems += 'TabExpansion2 threw: ' + (Get-WatchedError $_)
        }
    }
    Write-Answer 'row', $line, $global:watch.Called, $global:watch.Produced, $global:watch.Strict, $global:watch.Given
    foreach ($offer in $offers) {
        $values = @()
        try {
            $values = @(Invoke-Expression ('Get-Argument ' + $offer[0]))
        } catch {
            $global:watch.Problems += "running [$($offer[0])] threw: " + (Get-WatchedError $_)
        }
        Write-Answer (@('offer', $offer[1], $offer[0]) + $values)
    }
    foreach ($problem in $global:watch.Problems) { Write-Answer 'problem', $problem }
}

# Loads a stub by its path, or placemat's own script in one of the ways a user would.
function Get-Script([string]$how) {
    $file = Join-Path (Split-Path $Answers) 'placemat-completion.ps1'
    switch ($how) {
        'pipe' { & $Binary completions powershell | Out-String }
        'redirect' {
            & $Binary completions powershell > $file
            ". '" + $file.Replace("'", "''") + "'"
        }
        default { ". '" + $how.Replace("'", "''") + "'" }
    }
}

Write-Answer 'shell', $PSVersionTable.PSEdition, ([string]$PSVersionTable.PSVersion)
Set-Variable -Name HOME -Value $UserHome -Scope Global -Force
foreach ($instruction in [System.IO.File]::ReadAllLines($Instructions, $utf8)) {
    [Console]::Out.WriteLine($instruction)
    $verb, $argument = $instruction -split "`t", 2
    # An instruction that fails is reported, and the rest still run.
    try {
        switch ($verb) {
            'load' {
                $global:watch.Inner = $null
                Get-Script $argument | Invoke-Expression
                if ($null -eq $global:watch.Inner) { throw "$argument registered no completer" }
                Write-Answer 'loaded', $argument, $global:watch.Registered
            }
            'strict' { Set-StrictMode -Version Latest }
            'cd' { Set-Location -LiteralPath $argument }
            'row' {
                $cursor, $line = $argument -split "`t", 2
                Write-Row $cursor $line
            }
            default { throw "unknown instruction $verb" }
        }
    } catch {
        Write-Answer 'failed', $instruction, (Get-WatchedError $_)
    }
}
exit 0
