#requires -Version 5.1
$ErrorActionPreference = 'Stop'
$installer = Join-Path $PSScriptRoot 'install.ps1'
if ((Get-FileHash -LiteralPath $installer).Hash -ne (Get-FileHash -LiteralPath (Join-Path $PSScriptRoot '..\install.ps1')).Hash) {
    throw 'Installer copies differ'
}
$parseErrors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile($installer, [ref]$null, [ref]$parseErrors)
if ($parseErrors) { throw ($parseErrors -join "; ") }
$names = 'Assert-UpdateDirectory', 'Test-UpdateFile', 'Assert-UpdateStage', 'Invoke-StagedUpdate', 'Remove-UpdateStage', 'Register-Installation'
foreach ($node in $ast.EndBlock.Statements) {
    if ($node -is [Management.Automation.Language.FunctionDefinitionAst] -and $node.Name -in $names) {
        . ([scriptblock]::Create($node.Extent.Text))
    }
}

function Stop-RunningAppProcesses { $script:stops++ }
function Start-Sleep([int]$Milliseconds) { if ($Milliseconds -ne 750) { throw 'Unexpected delay' } }

function Assert-TestPath([string]$Path) {
    $full = [IO.Path]::GetFullPath($Path)
    if (-not $full.StartsWith("$sandbox\", [StringComparison]::OrdinalIgnoreCase)) { throw "Outside sandbox: $full" }
    $current = $full
    while ($current -ne $temp) {
        if ((Get-Item -LiteralPath $current -Force -ErrorAction Ignore).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Unexpected link: $current"
        }
        $current = [IO.Path]::GetDirectoryName($current)
    }
}

function Test-Path([string]$LiteralPath, [string]$PathType = 'Any') {
    if ($LiteralPath.StartsWith('HKCU:\')) { return $true }
    Assert-TestPath $LiteralPath
    Microsoft.PowerShell.Management\Test-Path -LiteralPath $LiteralPath -PathType $PathType
}

function Write-Host {}
function Get-UserPathValue { return '' }
function Set-UserPathValue($NewPath) {
    if ($NewPath -ne "$root\bin") { throw 'Wrong PATH entry' }
    if ($case -eq 'path') { throw 'Injected path failure' }
}
function Send-EnvironmentChangeNotification {}
function Set-ItemProperty($Path, $Name, $Value) {
    if ($case -eq 'startup') { throw 'Injected startup failure' }
}
function Get-ShortcutDirectory($Name) { Join-Path $root $Name }
function New-AppShortcut($ShortcutPath, $TargetPath, $WorkingDirectory) {
    Assert-TestPath $ShortcutPath
    if ($case -eq 'shortcut' -and $ShortcutPath -eq "$root\Programs\UltraFastYT.lnk") { throw 'Injected shortcut failure' }
}
function New-ItemProperty($LiteralPath, $Name, $Value, $PropertyType, [switch]$Force) {
    if ($Name -eq 'NoRepair') {
        if ([IO.File]::ReadAllText("$stage\rollback\bin\UltraFastYT.exe") -ne 'old bin\UltraFastYT.exe') { throw 'Backup unavailable during registration' }
        if ($case -eq 'missingBackup') {
            Remove-Item -LiteralPath "$stage\rollback\bin\UltraFastYT.exe" -Force
            throw 'Injected registry failure'
        }
        if ($case -in 'registry','registryRestore') { throw 'Injected registry failure' }
        $script:registered = $true
    }
}

function Copy-Item([string]$LiteralPath, [string]$Destination, [switch]$Force) {
    Assert-TestPath $LiteralPath
    Assert-TestPath $Destination
    if ($case -eq 'backup' -and $Destination -eq "$stage\rollback\README.md") { throw 'Injected backup failure' }
    if ($case -eq 'restoreFirst' -and $LiteralPath -eq "$stage\rollback\README.md") { throw 'Injected restoreFirst failure' }
    if ($case -in 'restore','registryRestore' -and $LiteralPath -eq "$stage\rollback\bin\UltraFastYT.exe") { throw 'Injected restore failure' }
    if ($LiteralPath -eq "$stage\bin\rytm.cmd" -and ($case -eq 'binary' -or ($case -eq 'retry' -and $script:stops -lt 3))) {
        [IO.File]::WriteAllText($Destination, 'partial')
        throw 'Injected binary failure'
    }
    Microsoft.PowerShell.Management\Copy-Item -LiteralPath $LiteralPath -Destination $Destination -Force:$Force
    if ($case -in 'late','restore','restoreFirst' -and $LiteralPath -eq "$stage\README.md") { throw 'Injected late failure' }
}

function Remove-Item([string]$LiteralPath, [switch]$Force, [switch]$Recurse) {
    Assert-TestPath $LiteralPath
    if ($LiteralPath -eq "$root\Programs\RustYouTubeMusic\UltraFastYT.lnk") { return }
    Microsoft.PowerShell.Management\Remove-Item -LiteralPath $LiteralPath -Force:$Force -Recurse:$Recurse
    if ($case -eq 'legacy' -and $LiteralPath -eq "$root\bin\ryt.exe") { throw 'Injected legacy failure' }
}

$temp = (Get-Item -LiteralPath ([IO.Path]::GetTempPath())).FullName.TrimEnd('\')
$sandbox = Join-Path $temp ('ufyt-test-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $sandbox | Out-Null
try {
    foreach ($case in 'backup','binary','legacy','late','restore','restoreFirst','retry','success','directory','path','startup','shortcut','registry','registryRestore','missingBackup') {
        $root = Join-Path $sandbox $case
        $stage = Join-Path $root ('.staging-' + [guid]::NewGuid().ToString('N'))
        New-Item -ItemType Directory -Path "$root\bin","$stage\bin" | Out-Null
        $old = 'bin\UltraFastYT.exe','bin\rytm.exe','bin\ryt.exe','bin\ryt.cmd','README.md','LICENSE','bin\other.dat','notes.txt'
        $new = 'bin\UltraFastYT.exe','bin\rytm.cmd','uninstall.ps1','README.md'
        if ($case -eq 'success') { $new += 'bin\ryt.cmd' }
        foreach ($name in $old) { [IO.File]::WriteAllText("$root\$name", "old $name") }
        foreach ($name in $new) { [IO.File]::WriteAllText("$stage\$name", "new $name") }
        if ($case -eq 'directory') { New-Item -ItemType Directory -Path "$root\uninstall.ps1" | Out-Null }
        $script:registered = $false
        $script:stops = 0
        $keep = $false
        $message = ''
        try { Invoke-StagedUpdate $root $stage ([ref]$keep) }
        catch { $message = $_.Exception.Message }
        finally { if (-not $keep) { Remove-UpdateStage $root $stage } }

        $success = $case -in 'retry','success'
        if ($case -in 'path','startup','shortcut','registry','registryRestore','missingBackup' -and $message -notmatch 'partially updated') { throw "Missing registration warning: $message" }
        if ($success -and $message) { throw $message }
        if ($success -ne $script:registered) { throw "$case registration state" }
        if ($case -eq 'missingBackup') {
            if ($message -notmatch 'trusted previous release' -or -not $message.Contains("$stage\rollback\bin\UltraFastYT.exe") -or
                [IO.File]::ReadAllText("$stage\rollback\README.md") -ne 'old README.md') { throw "Missing backup guidance: $message" }
        } elseif ($case -eq 'registryRestore') {
            if ($message -notmatch 'Injected restore failure' -or -not $message.Contains("copy '$stage\rollback\bin\UltraFastYT.exe' to '$root\bin\UltraFastYT.exe'")) { throw "Missing recovery instructions: $message" }
        } elseif ($case -eq 'directory') {
            if ($message -notmatch 'Unsafe update file' -or [IO.Directory]::GetFileSystemEntries("$root\uninstall.ps1").Length) { throw "Directory collision: $message" }
        } elseif (-not $success -and $message -notmatch "Injected $case failure") { throw "$case unexpected error: $message" }
        $expectedStops = if ($case -in 'backup','directory') { 0 } elseif ($case -in 'binary','retry') { 3 } else { 1 }
        if ($script:stops -ne $expectedStops) { throw "$case unexpected stop count" }
        if ($keep -ne ($case -in 'restore','restoreFirst','registryRestore','missingBackup') -or (Test-Path -LiteralPath $stage) -ne $keep) { throw "$case stage cleanup" }
        if ($keep -and $case -ne 'missingBackup' -and (-not $message.Contains("$stage\rollback") -or $message -notmatch 'Injected (late|registry) failure' -or
            [IO.File]::ReadAllText("$stage\rollback\bin\UltraFastYT.exe") -ne 'old bin\UltraFastYT.exe')) { throw "Backup lost: $message" }
        foreach ($name in ($old + $new | Select-Object -Unique)) {
            if ($case -eq 'directory' -and $name -eq 'uninstall.ps1') { continue }
            if (($success -and $name -in $new) -or ($case -in 'restore','registryRestore','missingBackup' -and $name -eq 'bin\UltraFastYT.exe') -or ($case -eq 'restoreFirst' -and $name -eq 'README.md')) { $expected = "new $name" }
            elseif ($name -in $old -and -not ($success -and $name -in 'bin\rytm.exe','bin\ryt.exe','bin\ryt.cmd')) { $expected = "old $name" }
            else { $expected = $null }
            $actual = if (Test-Path -LiteralPath "$root\$name") { [IO.File]::ReadAllText("$root\$name") }
            if ($actual -ne $expected) { throw "$case mismatch at $name ($actual)" }
        }
        Write-Output "PASS $case"
    }
} finally {
    if ([IO.Path]::GetDirectoryName($sandbox) -ne $temp -or [IO.Path]::GetFileName($sandbox) -notmatch '^ufyt-test-[a-f0-9]{32}$') {
        throw 'Invalid sandbox'
    }
    Assert-UpdateDirectory $sandbox
    foreach ($item in Get-ChildItem -LiteralPath $sandbox -Force -Recurse) { Assert-TestPath $item.FullName }
    Microsoft.PowerShell.Management\Remove-Item -LiteralPath $sandbox -Recurse -Force
}
