#requires -Version 5.1

<#
.SYNOPSIS
    Removes RustYouTubeMusic / UltraFastYT from this computer.

.DESCRIPTION
    Gracefully stops running UltraFastYT, rytm, and ryt processes before
    removing binaries, removes the Desktop and Start Menu shortcuts, removes
    the startup registry entry, removes the install bin folder from the user
    PATH and broadcasts WM_SETTINGCHANGE, and deletes the installation folder.

    This script never uses -WindowStyle Hidden and never writes executables
    to %TEMP%.

.PARAMETER InstallDir
    Installation root to remove. Default: %LOCALAPPDATA%\RustYouTubeMusic.

.EXAMPLE
    .\uninstall.ps1

.EXAMPLE
    .\uninstall.ps1 -InstallDir D:\Apps\rytm
#>

[CmdletBinding()]
param(
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'RustYouTubeMusic')
)

$ErrorActionPreference = 'Stop'
$RunKeyName = 'RustYouTubeMusic'
$AppNames = @('UltraFastYT', 'rytm', 'ryt')

function Get-UserPathValue {
    $envKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $false)
    if (-not $envKey) { return $null }
    try {
        return $envKey.GetValue('Path', $null, [Microsoft.Win32.RegistryValueOptions]::DoNotExpandEnvironmentNames)
    } finally {
        $envKey.Close()
    }
}

function Set-UserPathValue {
    param([string]$NewPath)

    $envKey = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey('Environment', $true)
    if (-not $envKey) {
        [Environment]::SetEnvironmentVariable('Path', $NewPath, 'User')
        return
    }
    try {
        $kind = [Microsoft.Win32.RegistryValueKind]::ExpandString
        if ($envKey.GetValueNames() -contains 'Path') {
            $kind = $envKey.GetValueKind('Path')
        }
        $envKey.SetValue('Path', $NewPath, $kind)
    } finally {
        $envKey.Close()
    }
}

function Send-EnvironmentChangeNotification {
    # Best effort broadcast so running shells and Explorer notice the PATH change.
    try {
        if (-not ('UltraFastYTUninstall.NativeMethods' -as [type])) {
            Add-Type -Namespace UltraFastYTUninstall -Name NativeMethods -MemberDefinition @'
[DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Auto)]
public static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint Msg, UIntPtr wParam, string lParam, uint fuFlags, uint uTimeout, out UIntPtr lpdwResult);
'@
        }
        $result = [UIntPtr]::Zero
        $null = [UltraFastYTUninstall.NativeMethods]::SendMessageTimeout([IntPtr]0xFFFF, 0x001A, [UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$result)
    } catch {
        # New terminals still pick the PATH change up from the registry.
    }
}

function Get-InstalledAppProcesses {
    $installedExecutables = $AppNames | ForEach-Object { Join-Path $InstallDir "bin\$_.exe" }
    Get-Process -Name $AppNames -ErrorAction SilentlyContinue | Where-Object {
        $_.Path -in $installedExecutables
    }
}

function Stop-RunningAppProcesses {
    # Graceful close first, then force, so binaries are never deleted while a
    # running UltraFastYT, rytm, or ryt process keeps them locked.
    $running = @(Get-InstalledAppProcesses)
    if ($running.Count -eq 0) { return }

    $seen = @($running | Select-Object -ExpandProperty ProcessName -Unique | Sort-Object)
    Write-Host ('Stopping running processes: {0} ...' -f ($seen -join ', '))

    foreach ($process in $running) {
        try {
            if (-not $process.HasExited) { $null = $process.CloseMainWindow() }
        } catch {
            # Windowless or already exiting process, the wait below handles it.
        }
    }

    $deadline = (Get-Date).AddSeconds(5)
    do {
        Start-Sleep -Milliseconds 250
        $running = @(Get-InstalledAppProcesses)
    } until ($running.Count -eq 0 -or (Get-Date) -ge $deadline)

    if ($running.Count -gt 0) {
        $running | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 500
    }
}

$InstallDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($InstallDir)
$InstallDir = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
$root = [IO.Path]::GetPathRoot("$InstallDir\")
if ($InstallDir -eq $root.TrimEnd('\')) { throw "Refusing to delete a drive or share root: $InstallDir" }

$binDir = Join-Path $InstallDir 'bin'
if (Test-Path -LiteralPath $InstallDir -PathType Container) {
    for ($dir = Get-Item -LiteralPath $InstallDir -Force; $dir; $dir = $dir.Parent) {
        if ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw "Refusing to uninstall through a reparse point: $($dir.FullName)"
        }
    }
    $binItem = Get-Item -LiteralPath $binDir -Force -ErrorAction SilentlyContinue
    if ($binItem -and ($binItem.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Refusing to uninstall through a reparse point: $binDir"
    }
    if ($env:APPDATA) {
        foreach ($dataName in @('RustYouTubeMusic', 'rytm')) {
            $dataPath = [IO.Path]::GetFullPath((Join-Path $env:APPDATA $dataName)).TrimEnd('\')
            if ($InstallDir -ieq $dataPath -or $dataPath.StartsWith("$InstallDir\", [StringComparison]::OrdinalIgnoreCase) -or
                $InstallDir.StartsWith("$dataPath\", [StringComparison]::OrdinalIgnoreCase)) {
                throw "Refusing to delete the user data location: $InstallDir"
            }
        }
    }

    $hasMarker = (Test-Path -LiteralPath (Join-Path $binDir 'rytm.exe') -PathType Leaf) -or
        (Test-Path -LiteralPath (Join-Path $binDir 'UltraFastYT.exe') -PathType Leaf)
    if (-not $hasMarker) { throw "No RustYouTubeMusic install marker found in $InstallDir." }
}

Write-Host "Uninstalling RustYouTubeMusic from $InstallDir ..."

Stop-RunningAppProcesses

$desktopDir = [Environment]::GetFolderPath('Desktop')
if ($desktopDir) {
    $desktopShortcut = Join-Path $desktopDir 'UltraFastYT.lnk'
    if (Test-Path -LiteralPath $desktopShortcut) {
        Remove-Item -LiteralPath $desktopShortcut -Force -ErrorAction SilentlyContinue
        Write-Host "Removed shortcut: $desktopShortcut"
    }
}

$programsDir = [Environment]::GetFolderPath('Programs')
if (-not $programsDir -and $env:APPDATA) {
    $programsDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
}
if ($programsDir) {
    Remove-Item -LiteralPath (Join-Path $programsDir 'UltraFastYT.lnk') -Force -ErrorAction SilentlyContinue
    $startMenuDir = Join-Path $programsDir 'RustYouTubeMusic'
    $startMenuShortcut = Join-Path $startMenuDir 'UltraFastYT.lnk'
    if (Test-Path -LiteralPath $startMenuShortcut) {
        Remove-Item -LiteralPath $startMenuShortcut -Force -ErrorAction SilentlyContinue
        Write-Host "Removed shortcut: $startMenuShortcut"
    }
    if (Test-Path -LiteralPath $startMenuDir -PathType Container) {
        $remaining = @(Get-ChildItem -LiteralPath $startMenuDir -Force -ErrorAction SilentlyContinue)
        if ($remaining.Count -eq 0) {
            Remove-Item -LiteralPath $startMenuDir -Force -ErrorAction SilentlyContinue
            Write-Host "Removed empty Start Menu folder: $startMenuDir"
        }
    }
}

$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$runKeyItem = Get-Item -LiteralPath $runKey -ErrorAction SilentlyContinue
if ($runKeyItem -and ($null -ne $runKeyItem.GetValue($RunKeyName))) {
    Remove-ItemProperty -LiteralPath $runKey -Name $RunKeyName -ErrorAction SilentlyContinue
    Write-Host 'Startup registry entry removed.'
}

$userPath = Get-UserPathValue
if ($userPath) {
    $entries = @($userPath -split ';' | Where-Object { $_ -and $_.Trim() })
    $kept = @($entries | Where-Object { $_.TrimEnd('\') -ine $binDir.TrimEnd('\') })
    if ($kept.Count -ne $entries.Count) {
        Set-UserPathValue -NewPath ($kept -join ';')
        Send-EnvironmentChangeNotification
        Write-Host "Removed $binDir from the user PATH."
    }
}

if (Test-Path -LiteralPath $InstallDir -PathType Container) {
    $parentDir = [IO.Path]::GetDirectoryName($InstallDir)
    $comparison = [StringComparison]::OrdinalIgnoreCase
    $processDir = [Environment]::CurrentDirectory
    if ($PWD.Provider.Name -eq 'FileSystem' -and
        ($PWD.ProviderPath.Equals($InstallDir, $comparison) -or
         $PWD.ProviderPath.StartsWith("$InstallDir\", $comparison))) {
        Set-Location -LiteralPath $parentDir -ErrorAction Stop
    }
    if ($processDir.Equals($InstallDir, $comparison) -or
        $processDir.StartsWith("$InstallDir\", $comparison)) {
        [Environment]::CurrentDirectory = $parentDir
    }
    for ($attempt = 1; $attempt -le 3; $attempt++) {
        try {
            Remove-Item -LiteralPath $InstallDir -Recurse -Force -ErrorAction Stop
            break
        } catch {
            if ($attempt -eq 3) { throw }
            Stop-RunningAppProcesses
            Start-Sleep -Milliseconds 500
        }
    }
    Write-Host "Removed $InstallDir."
}

$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\RustYouTubeMusic'
if (Test-Path -LiteralPath $uninstallKey) {
    Remove-Item -LiteralPath $uninstallKey -Recurse -Force
}
Write-Host 'RustYouTubeMusic uninstalled.'
