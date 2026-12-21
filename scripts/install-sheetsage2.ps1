#requires -Version 5.1

<#
.SYNOPSIS
    Installs or updates the optional local SheetSage2 sidecar under %LOCALAPPDATA%\LocalTools\SheetSage2.
    SheetSage2 weights are CC BY-NC 4.0 (non-commercial) and are not bundled with UltraFastYT.
#>

[CmdletBinding()]
param(
    [string]$InstallRoot = (Join-Path $env:LOCALAPPDATA 'LocalTools\SheetSage2'),
    [string]$SeedModelDir = '',
    [string]$ReusePython = '',
    [ValidateRange(1, 65535)][int]$Port = 17862,
    [ValidateSet('auto', 'cpu', 'cuda', 'mps')][string]$Device = 'auto',
    [ValidateSet('auto', 'cu128', 'cu126', 'cpu', 'skip')][string]$Backend = 'auto',
    [switch]$NonInteractive,
    [switch]$DetectOnly,
    [ValidateRange(0, 32)][int]$Threads = 0
)

$ErrorActionPreference = 'Stop'
$InstallRoot = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($InstallRoot)

function Get-SheetSageHardwareReport {
    $system = Get-CimInstance Win32_ComputerSystem -ErrorAction SilentlyContinue
    $ram = [long][Math]::Floor($system.TotalPhysicalMemory / 1MB)
    $cores = [Environment]::ProcessorCount
    $disk = $null
    $target = [System.IO.Path]::GetFullPath($InstallRoot)
    try {
        $drive = [System.IO.DriveInfo]::new([System.IO.Path]::GetPathRoot($target))
        if ($drive.IsReady) { $disk = [long][Math]::Floor($drive.AvailableFreeSpace / 1MB) }
    } catch {
        Write-Verbose "Could not query free disk space for $target"
    }

    $gpus = @()
    $bestMajor = 0
    $smi = Get-Command nvidia-smi -CommandType Application -ErrorAction SilentlyContinue
    if ($smi) {
        $info = New-Object System.Diagnostics.ProcessStartInfo
        $info.FileName = $smi.Source
        $info.Arguments = '--query-gpu=name,memory.total,compute_cap --format=csv,noheader,nounits'
        $info.CreateNoWindow = $true
        $info.UseShellExecute = $false
        $info.RedirectStandardOutput = $true
        $info.RedirectStandardError = $true
        try {
            $process = [System.Diagnostics.Process]::Start($info)
            try {
                $stdout = $process.StandardOutput.ReadToEndAsync()
                $stderr = $process.StandardError.ReadToEndAsync()
                if (-not $process.WaitForExit(1500)) {
                    $process.Kill()
                    [void]$process.WaitForExit(500)
                } elseif ($process.ExitCode -eq 0 -and $stdout.Wait(250)) {
                    foreach ($line in ($stdout.Result -split '\r?\n')) {
                        if ($line -notmatch '^(.+),\s*([^,]+),\s*([^,]+)\s*$') { continue }
                        $name = $Matches[1].Trim()
                        $memory = $Matches[2].Trim()
                        $capability = $Matches[3].Trim()
                        $gpu = @{ name = $name; vendor = 'nvidia' }
                        if ($memory -match '^\d+$') { $gpu.vram_mb = [long]$memory }
                        if ($capability -match '^(\d+)\.(\d+)$') {
                            $major = [int]$Matches[1]
                            $gpu.compute_capability = @($major, [int]$Matches[2])
                            if ($null -eq $gpu.vram_mb -or $gpu.vram_mb -ge 4000) { $bestMajor = [Math]::Max($bestMajor, $major) }
                        }
                        $gpus += $gpu
                    }
                }
            } finally {
                $process.Dispose()
            }
        } catch {
            Write-Verbose 'NVIDIA GPU query failed.'
        }
    }
    if ($gpus.Count -eq 0) {
        $gpus = @(Get-CimInstance Win32_VideoController -ErrorAction SilentlyContinue | ForEach-Object {
            $vendor = switch -Regex ($_.Name) {
                'NVIDIA' { 'nvidia'; break }
                'AMD|Radeon' { 'amd'; break }
                'Intel' { 'intel'; break }
                default { 'other' }
            }
            $gpu = @{ name = $_.Name; vendor = $vendor }
            if ($_.AdapterRAM) { $gpu.vram_mb = [long][Math]::Floor($_.AdapterRAM / 1MB) }
            $gpu
        })
    }

    $recommended = if (($ram -gt 0 -and $ram -lt 7168) -or ($null -ne $disk -and $disk -lt 5120)) {
        'skip'
    } elseif ($bestMajor -ge 10) {
        'cu128'
    } elseif ($bestMajor -ge 7) {
        'cu126'
    } else {
        'cpu'
    }
    $arch = switch ([System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()) {
        'X64' { 'x86_64' }
        'Arm64' { 'aarch64' }
        default { $_.ToLowerInvariant() }
    }
    [ordered]@{
        os = 'windows'
        arch = $arch
        logical_cores = $cores
        total_ram_mb = $ram
        free_disk_mb = $disk
        gpus = $gpus
        recommended_backend = $recommended
        recommended_threads = [int][Math]::Min(8, [Math]::Max(2, [Math]::Floor($cores / 2)))
    }
}

if ($Backend -eq 'skip' -and -not $DetectOnly) {
    Write-Host 'SheetSage2 installation skipped.'
    exit 0
}
$Hardware = Get-SheetSageHardwareReport
if ($DetectOnly) {
    $Hardware | ConvertTo-Json -Depth 5
    exit 0
}
$RequestedBackend = $Backend
if ($Backend -eq 'auto') {
    $Backend = $Hardware.recommended_backend
    if (-not $NonInteractive -and -not [Console]::IsInputRedirected) {
        $Hardware | ConvertTo-Json -Depth 5 | Write-Host
        $Choice = (Read-Host "SheetSage2 backend (cu128/cu126/cpu/skip) [$Backend]").Trim().ToLowerInvariant()
        if ($Choice) { $Backend = $Choice }
        if ($Backend -notin 'cu128', 'cu126', 'cpu', 'skip') { throw "Unknown backend $Backend" }
    }
}
if ($Backend -eq 'skip') {
    Write-Host 'SheetSage2 installation skipped.'
    exit 0
}
if ($Threads -eq 0) { $Threads = $Hardware.recommended_threads }
$BackendDevice = if ($Backend -eq 'cpu') { 'cpu' } else { 'cuda' }
if (-not $ReusePython) {
    $Device = $BackendDevice
} elseif ($RequestedBackend -eq 'auto') {
    $Device = 'auto'
}

$Revision = 'fc5537d158e6045d5f45b3410c831fce638ca4c1'
$ServerSrc = Join-Path $PSScriptRoot 'sheetsage2_server.py'
if (-not (Test-Path -LiteralPath $ServerSrc -PathType Leaf)) {
    throw "Missing server script at $ServerSrc"
}

$DataDir = Join-Path $InstallRoot 'data'
$ModelDir = Join-Path $InstallRoot 'models\SheetSage2'
$ServerDst = Join-Path $InstallRoot 'server.py'
New-Item -ItemType Directory -Path $InstallRoot, $DataDir, $ModelDir -Force | Out-Null

Copy-Item -LiteralPath $ServerSrc -Destination $ServerDst -Force

$ConfigJson = Join-Path $ModelDir 'config.json'
$WeightsFile = Join-Path $ModelDir 'model.safetensors'
if (-not ((Test-Path -LiteralPath $ConfigJson) -and (Test-Path -LiteralPath $WeightsFile))) {
    if ($SeedModelDir -and (Test-Path -LiteralPath (Join-Path $SeedModelDir 'model.safetensors'))) {
        Write-Host "Seeding SheetSage2 model from $SeedModelDir ..."
        Copy-Item -Path (Join-Path $SeedModelDir '*') -Destination $ModelDir -Recurse -Force
    }
}

$PythonExe = ''
if ($ReusePython) {
    $Resolved = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($ReusePython)
    if (-not (Test-Path -LiteralPath $Resolved -PathType Leaf)) {
        throw "ReusePython not found at $Resolved"
    }
    $PythonExe = $Resolved
} else {
    $VersionCheck = 'import sys; sys.exit(not ((3, 10) <= sys.version_info[:2] <= (3, 12)))'
    $VersionError = 'SheetSage2 requires Python 3.10-3.12 (numpy<2).'
    $VenvDir = Join-Path $InstallRoot 'venv'
    $VenvPy = Join-Path $VenvDir 'Scripts\python.exe'
    if (-not (Test-Path -LiteralPath $VenvPy -PathType Leaf)) {
        $BasePy = $null
        foreach ($Candidate in 'py -3.12', 'py -3.11', 'py -3.10', 'python3.12', 'python3.11', 'python3.10', 'python', 'python3') {
            $Exe, $Selector = $Candidate -split ' ', 2
            $Command = Get-Command $Exe -CommandType Application -ErrorAction SilentlyContinue | Select-Object -First 1
            if (-not $Command -or $Command.Source -like '*\Microsoft\WindowsApps\*') { continue }
            $PythonArgs = if ($Selector) { @($Selector) } else { @() }
            try {
                & $Command.Source @PythonArgs -I -c $VersionCheck 2>$null
                if ($LASTEXITCODE -eq 0) {
                    $BasePy = $Command.Source
                    break
                }
            } catch {
                continue
            }
        }
        if (-not $BasePy) { throw $VersionError }
        Write-Host "Creating Python virtual environment at $VenvDir ..."
        & $BasePy @PythonArgs -I -m venv $VenvDir
        if ($LASTEXITCODE -ne 0) {
            throw "venv creation failed with exit code $LASTEXITCODE"
        }
    }
    $PythonExe = $VenvPy
    & $PythonExe -I -c $VersionCheck
    if ($LASTEXITCODE -ne 0) { throw "$VersionError Replace the incompatible venv at $VenvDir." }
    Write-Host "Installing SheetSage2 Python dependencies ($Backend) ..."
    $TorchArgs = @('--force-reinstall', 'torch==2.8.0', 'torchaudio==2.8.0')
    if ($Backend -in 'cu128', 'cu126') {
        $TorchArgs += @('--index-url', "https://download.pytorch.org/whl/$Backend")
    }
    & $PythonExe -I -m pip install @TorchArgs
    if ($LASTEXITCODE -ne 0) {
        throw "Torch installation failed with exit code $LASTEXITCODE"
    }
    & $PythonExe -I -m pip install --index-url https://pypi.org/simple 'transformers==4.45.2' 'numpy<2' 'scipy==1.13.1' 'mir_eval==0.8.2' 'pretty_midi==0.2.10' 'huggingface_hub==0.36.0' 'safetensors==0.5.3' 'einops' 'mido==1.3.3' 'setuptools==78.1.1'
    if ($LASTEXITCODE -ne 0) {
        throw "pip install failed with exit code $LASTEXITCODE"
    }
}

if (-not ((Test-Path -LiteralPath $ConfigJson) -and (Test-Path -LiteralPath $WeightsFile))) {
    Write-Host "Downloading SheetSage2 weights ($Revision) from Hugging Face ..."
    $dlCode = "import sys; from huggingface_hub import snapshot_download; snapshot_download('sheet-sage/SheetSage2', revision=sys.argv[1], local_dir=sys.argv[2])"
    & $PythonExe -I -c $dlCode $Revision $ModelDir
    if ($LASTEXITCODE -ne 0) {
        throw "Model download failed with exit code $LASTEXITCODE"
    }
}

& $PythonExe -I $ServerDst --check --model-dir $ModelDir
if ($LASTEXITCODE -ne 0) {
    throw 'SheetSage2 dependency and local model verification failed'
}

$Settings = [ordered]@{
    python     = $PythonExe
    server     = $ServerDst
    model_dir  = $ModelDir
    model_name = "SheetSage2 ($($Revision.Substring(0, 7)))"
    endpoint   = "http://127.0.0.1:$Port"
    device     = $Device
    threads    = $Threads
    license    = 'CC BY-NC 4.0'
}
$SettingsPath = Join-Path $DataDir 'settings.json'
$Json = $Settings | ConvertTo-Json -Depth 4
[System.IO.File]::WriteAllText($SettingsPath, $Json, [Text.UTF8Encoding]::new($false))
Write-Host "Installed SheetSage2 settings at $SettingsPath"
