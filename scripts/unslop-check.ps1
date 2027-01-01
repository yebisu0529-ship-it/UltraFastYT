param([switch]$Json)

if ($args.Count -eq 1 -and $args[0] -ceq '--json') {
    $Json = $true
} elseif ($args.Count -gt 0) {
    Write-Error 'Usage: unslop-check.ps1 [-Json | --json]'
    exit 1
}

$detector = 'M:/Codex/home/skills/unslop-anything/scripts/detect.js'
if (-not (Test-Path -LiteralPath $detector -PathType Leaf)) {
    Write-Error "unslop-anything detector missing at $detector"
    exit 1
}

$project = Split-Path -Parent $PSScriptRoot
$detectorArgs = @($detector, (Join-Path $project 'ui'), (Join-Path $project 'docs'), '--platform', 'web')
if ($Json) {
    $detectorArgs += '--json'
}

$PSNativeCommandUseErrorActionPreference = $false
Push-Location -LiteralPath $project
try {
    & node @detectorArgs
    $detectorExitCode = $LASTEXITCODE
} finally {
    Pop-Location
}
exit $detectorExitCode
