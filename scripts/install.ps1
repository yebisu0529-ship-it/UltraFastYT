#requires -Version 5.1

<#
.SYNOPSIS
    Installs RustYouTubeMusic / UltraFastYT from GitHub Releases.

.DESCRIPTION
    Downloads the release ZIP for the requested version, verifies it against
    SHA256SUMS.txt, and installs UltraFastYT.exe plus the CLI wrappers
    (rytm.cmd and, in the full build, ryt.cmd) to %LOCALAPPDATA%\RustYouTubeMusic\bin.
    It stops running UltraFastYT/rytm/ryt processes before replacing binaries,
    removes legacy rytm.exe/ryt.exe copies, creates UltraFastYT desktop and
    Start Menu shortcuts, manages the user PATH, and registers UltraFastYT.exe
    for startup.

    Download and unpack staging lives in a hidden .staging-* folder inside the
    install directory, never in %TEMP%, so no executables are written to
    %TEMP%. This script never uses -WindowStyle Hidden and never launches the
    app minimized or hidden.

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
$AppNames = @('UltraFastYT', 'rytm', 'ryt')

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

function Send-EnvironmentChangeNotification {
    # Best effort broadcast so running shells and Explorer notice the PATH change.
    try {
        if (-not ('UltraFastYTInstall.NativeMethods' -as [type])) {
            Add-Type -Namespace UltraFastYTInstall -Name NativeMethods -MemberDefinition @'
[DllImport("user32.dll", SetLastError = true, CharSet = CharSet.Auto)]
public static extern IntPtr SendMessageTimeout(IntPtr hWnd, uint Msg, UIntPtr wParam, string lParam, uint fuFlags, uint uTimeout, out UIntPtr lpdwResult);
'@
        }
        $result = [UIntPtr]::Zero
        $null = [UltraFastYTInstall.NativeMethods]::SendMessageTimeout([IntPtr]0xFFFF, 0x001A, [UIntPtr]::Zero, 'Environment', 2, 5000, [ref]$result)
    } catch {
        # New terminals still pick the PATH change up from the registry.
    }
}

function Stop-RunningAppProcesses {
    # Graceful close first, then force, so binaries are never replaced or
    # deleted while a running UltraFastYT/rytm/ryt keeps them locked.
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

function New-AppShortcut {
    param([string]$ShortcutPath, [string]$TargetPath, [string]$WorkingDirectory)

    $shell = New-Object -ComObject WScript.Shell
    $shortcut = $shell.CreateShortcut($ShortcutPath)
    $shortcut.TargetPath = $TargetPath
    $shortcut.WorkingDirectory = $WorkingDirectory
    $shortcut.IconLocation = ('{0},0' -f $TargetPath)
    $shortcut.Description = 'UltraFastYT - YouTube & YouTube Music'
    # Window style is deliberately left at its Normal default: never hidden, never minimized.
    $shortcut.Save()
    Write-Host "Shortcut created: $ShortcutPath"
}

if ($Uninstall) {
    # Safety net for the branded binary: uninstall.ps1 stops rytm/ryt itself,
    # UltraFastYT is stopped here so the bin folder is never locked.
    Stop-RunningAppProcesses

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
        Unblock-File -LiteralPath $tempUninstaller -ErrorAction SilentlyContinue
        try {
            & $tempUninstaller -InstallDir $InstallDir
        } finally {
            Remove-Item -LiteralPath $tempUninstaller -Force -ErrorAction SilentlyContinue
        }
    }
    return
}

$InstallDir = [System.IO.Path]::GetFullPath($InstallDir)
$Version = Resolve-ReleaseVersion -Requested $Version
$artifactSuffix = ''
if ($MusicOnly) { $artifactSuffix = '-musiconly' }
$zipName = "RustYouTubeMusic-v$Version-x86_64-pc-windows-msvc$artifactSuffix.zip"
$tag = "v$Version"
$downloadBase = "$RepoUrl/releases/download/$tag"

# Stage the download and the unpack inside the install tree, never in %TEMP%:
# the ZIP contains executables and must not be unpacked into %TEMP%.
New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
$stage = Join-Path $InstallDir ('.staging-' + [Guid]::NewGuid().ToString('N'))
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

# Stop running copies first so the exes are not locked while replaced.
Stop-RunningAppProcesses

foreach ($legacyExe in @('rytm.exe', 'ryt.exe')) {
    $legacyPath = Join-Path $destBin $legacyExe
    if (Test-Path -LiteralPath $legacyPath) {
        Remove-Item -LiteralPath $legacyPath -Force -ErrorAction SilentlyContinue
    }
}

$maxCopyAttempts = 3
for ($attempt = 1; $attempt -le $maxCopyAttempts; $attempt++) {
    try {
        Copy-Item -Path (Join-Path $srcBin '*') -Destination $destBin -Force -ErrorAction Stop
        break
    } catch {
        if ($attempt -eq $maxCopyAttempts) { throw }
        Write-Host 'Copy failed, retrying after stopping running processes ...'
        Stop-RunningAppProcesses
        Start-Sleep -Milliseconds 750
    }
}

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
        Send-EnvironmentChangeNotification
        Write-Host "Added $destBin to the user PATH. Open a new terminal to use the rytm command."
    } else {
        Write-Host "$destBin is already on the user PATH."
    }
} else {
    Write-Host 'Skipping the user PATH edit (-NoPath).'
}

$runKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
$ultrafastytExe = Join-Path $destBin 'UltraFastYT.exe'
if (-not (Test-Path -LiteralPath $ultrafastytExe)) {
    throw "UltraFastYT.exe was not found at $ultrafastytExe"
}

if (-not $NoStartup) {
    New-Item -Path $runKey -Force | Out-Null
    Set-ItemProperty -Path $runKey -Name $RunKeyName -Value ('"{0}"' -f $ultrafastytExe)
    Write-Host 'Startup registry entry created for UltraFastYT.exe.'
} else {
    Write-Host 'Skipping the startup registry entry (-NoStartup).'
}

$desktopDir = [Environment]::GetFolderPath('Desktop')
if ($desktopDir) {
    New-AppShortcut -ShortcutPath (Join-Path $desktopDir 'UltraFastYT.lnk') -TargetPath $ultrafastytExe -WorkingDirectory $destBin
} else {
    Write-Warning 'Desktop folder could not be resolved, desktop shortcut skipped.'
}

$programsDir = [Environment]::GetFolderPath('Programs')
if ($programsDir) {
    $startMenuDir = Join-Path $programsDir 'RustYouTubeMusic'
    New-Item -ItemType Directory -Path $startMenuDir -Force | Out-Null
    New-AppShortcut -ShortcutPath (Join-Path $startMenuDir 'UltraFastYT.lnk') -TargetPath $ultrafastytExe -WorkingDirectory $destBin
} else {
    Write-Warning 'Start Menu Programs folder could not be resolved, Start Menu shortcut skipped.'
}

Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue

Write-Host ''
Write-Host "UltraFastYT v$Version installed."
Write-Host "  Binaries : $destBin"
Write-Host '  Shortcuts: Desktop\UltraFastYT.lnk and Start Menu\RustYouTubeMusic\UltraFastYT.lnk'
Write-Host '  Try      : rytm status'
Write-Host "  Release  : $RepoUrl/releases/tag/$tag"
