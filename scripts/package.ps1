#requires -Version 5.1

<#
.SYNOPSIS
    Builds and packages UltraFastYT release artifacts.

.DESCRIPTION
    Builds the release binaries, stages README.md, README.ja.md, LICENSE and
    the install scripts, then creates
    dist\UltraFastYT-v<Version>-windows-x86_64.zip and
    dist\SHA256SUMS.txt.

    Install scripts are canonical in scripts\install.ps1 and
    scripts\uninstall.ps1; package.ps1 refreshes the repo
    root copies that the release workflow uploads as standalone release
    assets. Staging happens in dist\.staging-*, never in %TEMP%, because the
    archive contains executables. This script never uses -WindowStyle Hidden.

.PARAMETER Version
    Version used in artifact names, for example 0.2.5. Default: 0.2.5.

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
    [string]$Version = '0.2.5',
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
            Write-Host 'Building the music only binary (cargo build --release --no-default-features --features desktop -p rytm-app --bin UltraFastYT)...'
            cargo build --release --no-default-features --features desktop -p rytm-app --bin UltraFastYT
        } else {
            Write-Host 'Building the full dual axis binary (cargo build --release -p rytm-app --bin UltraFastYT)...'
            cargo build --release -p rytm-app --bin UltraFastYT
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
$zipName = "UltraFastYT-v$Version-windows-x86_64$artifactSuffix.zip"

New-Item -ItemType Directory -Path $Dist -Force | Out-Null
New-Item -ItemType Directory -Path $Stage -Force | Out-Null

try {
    $stageBin = Join-Path $Stage 'bin'
    New-Item -ItemType Directory -Path $stageBin -Force | Out-Null

    $ultrafastytExe = Join-Path $ReleaseDir 'UltraFastYT.exe'
    if (-not (Test-Path -LiteralPath $ultrafastytExe)) {
        throw "UltraFastYT.exe not found at $ultrafastytExe. Build it first or drop -SkipBuild."
    }
    Copy-Item -LiteralPath $ultrafastytExe -Destination $stageBin -Force

    $shimDir = Join-Path $PSScriptRoot 'shims'
    $rytmShim = Join-Path $shimDir 'rytm.cmd'
    if (-not (Test-Path -LiteralPath $rytmShim)) {
        throw "rytm.cmd CLI shim not found at $rytmShim"
    }
    Copy-Item -LiteralPath $rytmShim -Destination $stageBin -Force

    if (-not $MusicOnly) {
        $rytShim = Join-Path $shimDir 'ryt.cmd'
        if (-not (Test-Path -LiteralPath $rytShim)) {
            throw "ryt.cmd CLI shim not found at $rytShim"
        }
        Copy-Item -LiteralPath $rytShim -Destination $stageBin -Force
    }

    foreach ($fileName in @('README.md', 'README.ja.md', 'LICENSE', 'THIRD_PARTY_NOTICES.md')) {
        $src = Join-Path $Root $fileName
        if (Test-Path -LiteralPath $src) {
            Copy-Item -LiteralPath $src -Destination $Stage -Force
        } else {
            Write-Warning "Missing $fileName, skipping it in the archive."
        }
    }

    foreach ($scriptName in @('install.ps1', 'uninstall.ps1')) {
        $canonical = Join-Path $PSScriptRoot $scriptName
        Copy-Item -LiteralPath $canonical -Destination (Join-Path $Root $scriptName) -Force
        Copy-Item -LiteralPath $canonical -Destination $Stage -Force
    }

    New-Item -ItemType Directory -Path $Dist -Force | Out-Null
    $zipPath = Join-Path $Dist $zipName
    if (Test-Path -LiteralPath $zipPath) { Remove-Item -LiteralPath $zipPath -Force }
    Write-Host "Creating $zipPath ..."
    Compress-Archive -Path (Join-Path $Stage '*') -DestinationPath $zipPath -Force

    $zipHash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $sumsPath = Join-Path $Dist 'SHA256SUMS.txt'
    $sumLines = Get-ChildItem -LiteralPath $Dist -Filter 'UltraFastYT-v*.zip' | ForEach-Object {
        $hash = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()
        "$hash  $($_.Name)"
    }
    [System.IO.File]::WriteAllText($sumsPath, (($sumLines -join [char]10) + [char]10), [Text.UTF8Encoding]::new($false))
} finally {
    Remove-Item -LiteralPath $Stage -Recurse -Force -ErrorAction SilentlyContinue
}

Write-Host ''
Write-Host 'Package complete.'
Write-Host "  ZIP : $zipPath"
Write-Host "  SUM : $sumsPath"
Write-Host "  $zipHash  $zipName"
