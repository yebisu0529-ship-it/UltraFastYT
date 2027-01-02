#requires -Version 5.1
$ErrorActionPreference = 'Stop'
$source = Join-Path $PSScriptRoot 'uninstall.ps1'
$errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($source, [ref]$null, [ref]$errors)
if ($errors) { throw $errors[0] }
$blocks = @($ast.EndBlock.Statements | Where-Object {
    $_ -is [Management.Automation.Language.IfStatementAst] -and
    $_.Extent.Text.Contains('Remove-Item -LiteralPath $InstallDir -Recurse')
})
if ($blocks.Count -ne 1) { throw 'Expected one install directory removal block.' }
$removeDirectory = [scriptblock]::Create($blocks[0].Extent.Text)

function Stop-RunningAppProcesses {}
function Start-Sleep { param($Milliseconds) }
function Remove-Item {
    [CmdletBinding()]
    param($LiteralPath, [switch]$Recurse, [switch]$Force)
    if ($LiteralPath -cne $target -or !$Recurse -or !$Force) { throw 'Unexpected removal' }
    $state.calls++
    if ($PWD.ProviderPath -ine $expected -or [Environment]::CurrentDirectory -ine $expectedProcess) {
        throw "$case before removal: PWD=$PWD process=$([Environment]::CurrentDirectory)"
    }
    if ($fail) { throw 'Simulated failure' }
    [IO.Directory]::Delete($child)
    [IO.Directory]::Delete($target)
}

$temp = [IO.Path]::GetFullPath([IO.Path]::GetTempPath())
$sandbox = Join-Path $temp ('ufyt-location-' + [guid]::NewGuid().ToString('N'))
if ((Test-Path -LiteralPath $sandbox) -or
    [IO.Path]::GetDirectoryName($sandbox) -ine $temp.TrimEnd('\')) { throw 'Unsafe sandbox' }
$target = Join-Path $sandbox 'app'
$child = Join-Path $target 'bin'
$sibling = Join-Path $sandbox 'app-other'
$InstallDir = $target
$originalProcess = [Environment]::CurrentDirectory
Push-Location
try {
    [void][IO.Directory]::CreateDirectory($sibling)
    foreach ($case in 'root', 'child', 'sibling', 'processOnly', 'shellOnly', 'mixedCase', 'failure') {
        [void][IO.Directory]::CreateDirectory($child)
        foreach ($path in $sandbox, $target, $child, $sibling) {
            $item = Get-Item -LiteralPath $path -Force
            if ($item.FullName -ine $path -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
                throw "Unexpected directory: $path"
            }
        }
        $state = @{ calls = 0 }
        $fail = $case -eq 'failure'
        $start = switch ($case) {
            root { $target }
            sibling { $sibling }
            processOnly { $sibling }
            mixedCase { Join-Path $sandbox 'APP\BIN' }
            default { $child }
        }
        $processStart = switch ($case) {
            processOnly { $child }
            shellOnly { $sibling }
            default { $start }
        }
        $expected = if ($start -eq $sibling) { $sibling } else { $sandbox }
        $expectedProcess = if ($processStart -eq $sibling) { $sibling } else { $sandbox }
        Set-Location -LiteralPath $start
        [Environment]::CurrentDirectory = $processStart
        try {
            & $removeDirectory
            if ($fail) { throw 'Expected removal to fail' }
        } catch {
            if (!$fail -or $_.Exception.Message -ne 'Simulated failure') { throw }
        }
        if ($PWD.ProviderPath -ine $expected -or !(Test-Path -LiteralPath $PWD.ProviderPath)) {
            throw "$case ended at $PWD instead of $expected"
        }
        if ($state.calls -ne (1 + 2 * [int]$fail)) { throw "$case unexpected retry count" }
        if ([Environment]::CurrentDirectory -ine $expectedProcess -or
            [IO.Directory]::Exists($target) -ne $fail -or ![IO.Directory]::Exists($sibling)) {
            throw "$case unexpected state after removal"
        }
        Write-Host "PASS $case"
    }
} finally {
    [Environment]::CurrentDirectory = $originalProcess
    Pop-Location
    foreach ($path in $child, $target, $sibling, $sandbox) {
        if ([IO.Directory]::Exists($path)) { [IO.Directory]::Delete($path) }
    }
}
