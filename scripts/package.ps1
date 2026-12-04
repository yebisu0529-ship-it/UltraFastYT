#requires -Version 5.1

<#
.SYNOPSIS
    Builds and packages RustYouTubeMusic release artifacts.

.DESCRIPTION
    Builds the release binaries, stages README.md, README.ja.md, LICENSE and
    the install scripts, then creates
    dist\RustYouTubeMusic-v<Version>-x86_64-pc-windows-msvc.zip and
    dist\SHA256SUMS.txt.

    Install scripts are canonical in scripts\install.ps1 and
    scripts\uninstall.ps1; when present there, package.ps1 refreshes the repo
    root copies that the release workflow uploads as standalone release
    assets. Staging happens in dist\.staging-*, never in %TEMP%, because the
    archive contains executables. This script never uses -WindowStyle Hidden.

.PARAMETER Version
    Version used in artifact names, for example 0.1.0. Default: 0.1.0.

.PARAMETER MusicOnly
    Package the music only build instead of the full dual axis build.

.PARAMETER SkipBuild
    Reuse existing target\release binaries instead of running cargo.

.EXAMPLE
    .\scripts\package.ps1

.EXAMPLE
    .\scripts\package.ps1 -MusicOnly
#>

[CmdletBinding()]
param(
    [string]$Version = '0.1.0',
    [switch]$MusicOnly,
    [switch]$SkipBuild
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

if (-not $PSScriptRoot) {
    throw 'Run this script as a file, for example: .\scripts\package.ps1'
}

$Version = $Version.Trim().TrimStart('v', 'V')
if (-not $Version) { throw 'Version must not be empty' }

$Root = Split-Path -Parent $PSScriptRoot
$ReleaseDir = Join-Path $Root 'target\release'
$Dist = Join-Path $Root 'dist'
$Stage = Join-Path $Dist ('.staging-' + [Guid]::NewGuid().ToString('N'))

if (-not $SkipBuild) {
    Push-Location $Root
    try {
        if ($MusicOnly) {
            Write-Host 'Building the music only binaries (cargo build --release --no-default-features -p rytm-app --bin rytm --bin UltraFastYT)...'
            cargo build --release --no-default-features -p rytm-app --bin rytm --bin UltraFastYT
        } else {
            Write-Host 'Building the full dual axis workspace (cargo build --release --workspace)...'
            cargo build --release --workspace
        }
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }
}

$artifactSuffix = ''
if ($MusicOnly) { $artifactSuffix = '-musiconly' }
$zipName = "RustYouTubeMusic-v$Version-x86_64-pc-windows-msvc$artifactSuffix.zip"

New-Item -ItemType Directory -Path $Dist -Force | Out-Null
New-Item -ItemType Directory -Path $Stage -Force | Out-Null

try {
    $stageBin = Join-Path $Stage 'bin'
    New-Item -ItemType Directory -Path $stageBin -Force | Out-Null

    $rytmExe = Join-Path $ReleaseDir 'rytm.exe'
    if (-not (Test-Path -LiteralPath $rytmExe)) {
        throw "rytm.exe not found at $rytmExe. Build it first or drop -SkipBuild."
    }
    Copy-Item -LiteralPath $rytmExe -Destination $stageBin -Force

    $ultrafastytExe = Join-Path $ReleaseDir 'UltraFastYT.exe'
    if (-not (Test-Path -LiteralPath $ultrafastytExe)) {
        throw "UltraFastYT.exe not found at $ultrafastytExe. Build it first or drop -SkipBuild."
    }
    Copy-Item -LiteralPath $ultrafastytExe -Destination $stageBin -Force

    if (-not $MusicOnly) {
        $rytExe = Join-Path $ReleaseDir 'ryt.exe'
        if (-not (Test-Path -LiteralPath $rytExe)) {
            throw "ryt.exe not found at $rytExe. The dual axis build needs the rustyoutube feature, which is on by default."
        }
        Copy-Item -LiteralPath $rytExe -Destination $stageBin -Force
    }

    foreach ($fileName in @('README.md', 'README.ja.md', 'LICENSE')) {
        $src = Join-Path $Root $fileName
        if (Test-Path -LiteralPath $src) {
            Copy-Item -LiteralPath $src -Destination $Stage -Force
        } else {
            Write-Warning "Missing $fileName, skipping it in the archive."
        }
    }

    # Install scripts are canonical in scripts\; the repo root copies are
    # generated artifacts that the release workflow uploads as standalone
    # release assets (the irm | iex one line installer downloads them).
    foreach ($scriptName in @('install.ps1', 'uninstall.ps1')) {
        $canonical = Join-Path $Root (Join-Path 'scripts' $scriptName)
        $legacy = Join-Path $Root $scriptName
        $src = $null
        if (Test-Path -LiteralPath $canonical) {
            $src = $canonical
            Copy-Item -LiteralPath $canonical -Destination $legacy -Force
            Write-Host "Refreshed $legacy from $canonical for the release workflow."
        } elseif (Test-Path -LiteralPath $legacy) {
            $src = $legacy
        }
        if ($src) {
            Copy-Item -LiteralPath $src -Destination $Stage -Force
        } elseif ($scriptName -eq 'install.ps1') {
            throw "install.ps1 not found at $canonical or $legacy. The release ZIP and the one line installer need it."
        } else {
            Write-Warning "Missing $scriptName, skipping it in the archive."
        }
    }

    New-Item -ItemType Directory -Path $Dist -Force | Out-Null
    $zipPath = Join-Path $Dist $zipName
    if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
    Write-Host "Creating $zipPath ..."
    Compress-Archive -Path (Join-Path $Stage '*') -DestinationPath $zipPath -Force

    $zipHash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $sumsPath = Join-Path $Dist 'SHA256SUMS.txt'
    $sumLines = Get-ChildItem -LiteralPath $Dist -Filter 'RustYouTubeMusic-*.zip' | ForEach-Object {
        $hash = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $($_.Name)"
    }
    [System.IO.File]::WriteAllLines($sumsPath, [string[]]$sumLines)
} finally {
    Remove-Item -LiteralPath $Stage -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host ''
Write-Host 'Package complete.'
Write-Host "  ZIP : $zipPath"
Write-Host "  SUM : $sumsPath"
Write-Host "  $zipHash  $zipName"
