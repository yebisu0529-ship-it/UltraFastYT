#requires -Version 5.1

<#
.SYNOPSIS
    Removes RustYouTubeMusic (rytm) from this computer.

.DESCRIPTION
    Stops running rytm and ryt processes, removes the startup registry entry,
    removes the install bin folder from the user PATH, and deletes the
    installation folder.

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

Write-Host "Uninstalling RustYouTubeMusic from $InstallDir ..."

foreach ($processName in @('rytm', 'ryt')) {
    Get-Process -Name $processName -ErrorAction SilentlyContinue |
        Stop-Process -Force -ErrorAction SilentlyContinue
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
        Write-Host "Removed $binDir from the user PATH."
    }
}

$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
$trimmedDir = $InstallDir.TrimEnd('\')
if ($trimmedDir -match '^[A-Za-z]:$' -or $trimmedDir -match '^\\\\[^\\]+\\[^\\]+$') {
    throw "Refusing to delete a drive or share root: $InstallDir"
}

if (Test-Path -LiteralPath $InstallDir -PathType Container) {
    $marker = Join-Path $binDir 'rytm.exe'
    if (Test-Path -LiteralPath $marker) {
        if ($env:USERPROFILE) { Set-Location -LiteralPath $env:USERPROFILE }
        Remove-Item -LiteralPath $InstallDir -Recurse -Force
        Write-Host "Removed $InstallDir."
    } else {
        Write-Warning "$InstallDir does not look like a RustYouTubeMusic install. The folder was kept, remove it manually if needed."
    }
} else {
    Write-Host "$InstallDir does not exist. Nothing to delete."
}

Write-Host 'RustYouTubeMusic uninstalled.'
