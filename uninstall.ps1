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

function Stop-RunningAppProcesses {
    # Graceful close first, then force, so binaries are never deleted while a
    # running UltraFastYT, rytm, or ryt process keeps them locked.
    $running = @(Get-Process -Name $AppNames -ErrorAction SilentlyContinue)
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
        $running = @(Get-Process -Name $AppNames -ErrorAction SilentlyContinue)
    } until ($running.Count -eq 0 -or (Get-Date) -ge $deadline)

    if ($running.Count -gt 0) {
        $running | Stop-Process -Force -ErrorAction SilentlyContinue
        Start-Sleep -Milliseconds 500
    }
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
if ($programsDir) {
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

$binDir = Join-Path $InstallDir 'bin'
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

$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
$trimmedDir = $InstallDir.TrimEnd('\')
if ($trimmedDir -match '^[A-Za-z]:$' -or $trimmedDir -match '^\\\\[^\\]+\\[^\\]+$') {
    throw "Refusing to delete a drive or share root: $InstallDir"
}

if (Test-Path -LiteralPath $InstallDir -PathType Container) {
    $hasMarker = (Test-Path -LiteralPath (Join-Path $binDir 'rytm.exe')) -or
        (Test-Path -LiteralPath (Join-Path $binDir 'UltraFastYT.exe'))
    if ($hasMarker) {
        if ($env:USERPROFILE) { Set-Location -LiteralPath $env:USERPROFILE }
        $maxDeleteAttempts = 3
        for ($attempt = 1; $attempt -le $maxDeleteAttempts; $attempt++) {
            try {
                Remove-Item -LiteralPath $InstallDir -Recurse -Force -ErrorAction Stop
                break
            } catch {
                if ($attempt -eq $maxDeleteAttempts) { throw }
                Write-Host 'Delete failed, retrying after stopping running processes ...'
                Stop-RunningAppProcesses
                Start-Sleep -Milliseconds 500
            }
        }
        Write-Host "Removed $InstallDir."
    } else {
        Write-Warning "$InstallDir does not look like a RustYouTubeMusic install. The folder was kept, remove it manually if needed."
    }
} else {
    Write-Host "$InstallDir does not exist. Nothing to delete."
}

Write-Host 'RustYouTubeMusic uninstalled.'
