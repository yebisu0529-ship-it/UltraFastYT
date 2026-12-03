#requires -Version 5.1

<#
.SYNOPSIS
    Installs RustYouTubeMusic (rytm) from GitHub Releases.

.DESCRIPTION
    Downloads the release ZIP for the requested version, verifies it against
    SHA256SUMS.txt, installs the binaries to %LOCALAPPDATA%\RustYouTubeMusic\bin,
    and manages the user PATH and the startup registry key.

.PARAMETER NoStartup
    Do not create the startup registry entry.

.PARAMETER NoPath
    Do not add the install bin folder to the user PATH.

.PARAMETER MusicOnly
    Install the music only ZIP instead of the full dual axis ZIP.

.PARAMETER InstallDir
    Installation root. Default: %LOCALAPPDATA%\RustYouTubeMusic.

.PARAMETER Version
    Release version, for example 0.1.0. Default: latest release.

.PARAMETER Uninstall
    Run the uninstaller instead of installing.

.EXAMPLE
    irm https://github.com/yebisu0529-ship-it/RustYouTubeMusic/releases/latest/download/install.ps1 | iex

.EXAMPLE
    .\install.ps1 -MusicOnly -NoStartup
#>

[CmdletBinding()]
param(
    [switch]$NoStartup,
    [switch]$NoPath,
    [switch]$MusicOnly,
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'RustYouTubeMusic'),
    [string]$Version = 'latest',
    [switch]$Uninstall
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch {
    # Older runtime, keep the default protocol set.
}

$Repo = 'yebisu0529-ship-it/RustYouTubeMusic'
$RepoUrl = "https://github.com/$Repo"
$LatestDownloadBase = "$RepoUrl/releases/latest/download"
$RunKeyName = 'RustYouTubeMusic'

function Resolve-ReleaseVersion {
    param([string]$Requested)

    if ($Requested -and $Requested -ne 'latest') {
        return $Requested.Trim().TrimStart('v', 'V')
    }

    $apiUrl = "https://api.github.com/repos/$Repo/releases/latest"
    $release = Invoke-RestMethod -Uri $apiUrl -Headers @{ 'User-Agent' = 'RustYouTubeMusic-Installer' }
    if (-not $release.tag_name) {
        throw "Could not read the latest release tag from $apiUrl"
    }
    return ([string]$release.tag_name).Trim().TrimStart('v', 'V')
}

function Test-Sha256Sum {
    param([string]$FilePath, [string]$SumsFilePath)

    $fileName = [System.IO.Path]::GetFileName($FilePath)
    $expected = $null
    foreach ($line in (Get-Content -LiteralPath $SumsFilePath)) {
        $trimmed = $line.Trim()
        if (-not $trimmed) { continue }
        $parts = $trimmed -split '\s+', 2
        if ($parts.Count -lt 2) { continue }
        if ($parts[1].Trim().TrimStart('*') -ieq $fileName) {
            $expected = $parts[0].Trim().ToLowerInvariant()
            break
        }
    }
    if (-not $expected) {
        throw "SHA256SUMS.txt does not contain an entry for $fileName"
    }
    $actual = (Get-FileHash -LiteralPath $FilePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "SHA256 mismatch for $fileName. Expected $expected, got $actual"
    }
}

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

if ($Uninstall) {
    $localUninstaller = $null
    if ($PSScriptRoot) {
        $candidate = Join-Path $PSScriptRoot 'uninstall.ps1'
        if (Test-Path -LiteralPath $candidate) { $localUninstaller = $candidate }
    }
    if ($localUninstaller) {
        & $localUninstaller -InstallDir $InstallDir
    } else {
        $tempUninstaller = Join-Path ([System.IO.Path]::GetTempPath()) ('rytm-uninstall-' + [Guid]::NewGuid().ToString('N') + '.ps1')
        Write-Host "Downloading uninstall.ps1 from $LatestDownloadBase ..."
        Invoke-WebRequest -UseBasicParsing -Uri "$LatestDownloadBase/uninstall.ps1" -OutFile $tempUninstaller
        try {
            & $tempUninstaller -InstallDir $InstallDir
        } finally {
            Remove-Item -LiteralPath $tempUninstaller -Force -ErrorAction SilentlyContinue
        }
    }
    return
}

$Version = Resolve-ReleaseVersion -Requested $Version
$artifactSuffix = ''
if ($MusicOnly) { $artifactSuffix = '-musiconly' }
$zipName = "RustYouTubeMusic-v$Version-x86_64-pc-windows-msvc$artifactSuffix.zip"
$tag = "v$Version"
$downloadBase = "$RepoUrl/releases/download/$tag"

$stage = Join-Path ([System.IO.Path]::GetTempPath()) ('rytm-install-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage -Force | Out-Null

Write-Host "Downloading $zipName from $downloadBase ..."
$zipPath = Join-Path $stage $zipName
$sumsPath = Join-Path $stage 'SHA256SUMS.txt'
Invoke-WebRequest -UseBasicParsing -Uri "$downloadBase/$zipName" -OutFile $zipPath
Invoke-WebRequest -UseBasicParsing -Uri "$downloadBase/SHA256SUMS.txt" -OutFile $sumsPath

Test-Sha256Sum -FilePath $zipPath -SumsFilePath $sumsPath
Write-Host 'SHA256 verified.'

$unpacked = Join-Path $stage 'unpacked'
Expand-Archive -LiteralPath $zipPath -DestinationPath $unpacked -Force

$srcBin = Join-Path $unpacked 'bin'
if (-not (Test-Path -LiteralPath $srcBin)) {
    $nested = Get-ChildItem -LiteralPath $unpacked -Directory |
        ForEach-Object { Join-Path $_.FullName 'bin' } |
        Where-Object { Test-Path -LiteralPath $_ } |
        Select-Object -First 1
    if ($nested) { $srcBin = $nested }
}
if (-not (Test-Path -LiteralPath $srcBin)) {
    throw 'The downloaded archive does not contain a bin folder'
}

$destBin = Join-Path $InstallDir 'bin'
New-Item -ItemType Directory -Path $destBin -Force | Out-Null
Copy-Item -Path (Join-Path $srcBin '*') -Destination $destBin -Force

foreach ($docName in @('README.md', 'README.ja.md', 'LICENSE')) {
    $docPath = Join-Path $unpacked $docName
    if (Test-Path -LiteralPath $docPath) {
        Copy-Item -LiteralPath $docPath -Destination $InstallDir -Force
    }
}

if (-not $NoPath) {
    $userPath = Get-UserPathValue
    if (-not $userPath) { $userPath = '' }
    $entries = @($userPath -split ';' | Where-Object { $_ -and $_.Trim() })
    $alreadyListed = @($entries | Where-Object { $_.TrimEnd('\') -ieq $destBin.TrimEnd('\') })
    if ($alreadyListed.Count -eq 0) {
        Set-UserPathValue -NewPath (($entries + $destBin) -join ';')
        Write-Host "Added $destBin to the user PATH. Open a new terminal to use the rytm command."
    } else {
        Write-Host "$destBin is already on the user PATH."
    }
} else {
    Write-Host 'Skipping the user PATH edit (-NoPath).'
}

$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$rytmExe = Join-Path $destBin 'rytm.exe'
if (-not $NoStartup) {
    if (-not (Test-Path -LiteralPath $rytmExe)) {
        throw "rytm.exe was not found at $rytmExe"
    }
    New-Item -Path $runKey -Force | Out-Null
    Set-ItemProperty -Path $runKey -Name $RunKeyName -Value ('"{0}"' -f $rytmExe)
    Write-Host 'Startup registry entry created.'
} else {
    Write-Host 'Skipping the startup registry entry (-NoStartup).'
}

Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue

Write-Host ''
Write-Host "RustYouTubeMusic v$Version installed."
Write-Host "  Binaries : $destBin"
Write-Host '  Try      : rytm status'
Write-Host "  Release  : $RepoUrl/releases/tag/$tag"
