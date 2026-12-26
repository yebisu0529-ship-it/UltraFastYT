#requires -Version 5.1

<#
.SYNOPSIS
    Installs UltraFastYT from GitHub Releases, a local build, or a local ZIP.
.PARAMETER Local
    Use target\release or SourceDir without contacting GitHub.
.PARAMETER SourceDir
    Local directory containing UltraFastYT.exe directly or under bin.
.PARAMETER Archive
    Local release ZIP.
.PARAMETER NoDesktop
    Skip creation of the Desktop shortcut.
#>

[CmdletBinding()]
param(
    [switch]$NoStartup,
    [switch]$NoPath,
    [switch]$NoDesktop,
    [switch]$Local,
    [string]$SourceDir,
    [string]$Archive,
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

$Repo = 'yebisu0529-ship-it/UltraFastYT'
$RepoUrl = "https://github.com/$Repo"
$RunKeyName = 'RustYouTubeMusic'
$AppNames = @('UltraFastYT', 'rytm', 'ryt')

function Resolve-ReleaseVersion {
    param([string]$Requested)

    if ($Requested -and $Requested -ne 'latest') {
        return $Requested.Trim().TrimStart('v', 'V')
    }

    $releasesUrl = "https://api.github.com/repos/$Repo/releases"
    $headers = @{ 'User-Agent' = 'UltraFastYT-Installer' }
    try {
        $release = Invoke-RestMethod -Uri "$releasesUrl/latest" -Headers $headers
    } catch {
        $release = $null
    }
    if (-not $release.tag_name) {
        $releases = Invoke-RestMethod -Uri "${releasesUrl}?per_page=1" -Headers $headers
        $release = @($releases)[0]
    }
    if (-not $release.tag_name) {
        throw "Could not read a release tag from $releasesUrl"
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

function Get-InstalledAppProcesses {
    $installedExecutables = $AppNames | ForEach-Object { Join-Path $InstallDir "bin\$_.exe" }
    Get-Process -Name $AppNames -ErrorAction SilentlyContinue | Where-Object {
        $_.Path -in $installedExecutables
    }
}

function Stop-RunningAppProcesses {
    # Graceful close first, then force, so binaries are never replaced or
    # deleted while a running UltraFastYT/rytm/ryt keeps them locked.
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

function Assert-UpdateDirectory([string]$Path) {
    $dir = Get-Item -LiteralPath $Path -Force
    if (-not $dir.PSIsContainer -or $dir.FullName -ine [IO.Path]::GetFullPath($Path) -or
        ($dir.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unsafe update directory: $Path"
    }
}

function Test-UpdateFile([string]$Root, [string]$Path) {
    Assert-UpdateDirectory $Root
    $parent = [IO.Path]::GetDirectoryName([IO.Path]::GetFullPath($Path))
    if ($parent -ine $Root) {
        if ($parent -ine (Join-Path $Root 'bin')) { throw "Unexpected update path: $Path" }
        Assert-UpdateDirectory $parent
    }
    $item = Get-Item -LiteralPath $Path -Force -ErrorAction Ignore
    if (-not $item) {
        if ([IO.Directory]::GetFileSystemEntries($parent, [IO.Path]::GetFileName($Path)).Length) {
            throw "Cannot inspect update file: $Path"
        }
        return $false
    }
    if ($item.PSIsContainer -or $item.FullName -ine $Path -or $item.LinkType -eq 'HardLink' -or
        ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Unsafe update file: $Path"
    }
    return $true
}

function Assert-UpdateStage([string]$InstallDir, [string]$Stage) {
    Assert-UpdateDirectory $InstallDir
    if ([IO.Path]::GetDirectoryName($Stage) -ine $InstallDir -or
        [IO.Path]::GetFileName($Stage) -notmatch '^\.staging-[a-f0-9]{32}$') {
        throw "Unexpected staging path: $Stage"
    }
    Assert-UpdateDirectory $Stage
}

function Get-ShortcutDirectory([string]$Name) {
    [Environment]::GetFolderPath($Name)
}

function Register-Installation([string]$destBin) {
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
        if (-not (Test-Path -LiteralPath $runKey)) { New-Item -Path $runKey -Force | Out-Null }
        Set-ItemProperty -Path $runKey -Name $RunKeyName -Value ('"{0}"' -f $ultrafastytExe)
        Write-Host 'Startup registry entry created for UltraFastYT.exe.'
    } else {
        Remove-ItemProperty -LiteralPath $runKey -Name $RunKeyName -ErrorAction SilentlyContinue
    }

    $desktopDir = Get-ShortcutDirectory 'Desktop'
    if ($desktopDir -and -not $NoDesktop) {
        New-AppShortcut -ShortcutPath (Join-Path $desktopDir 'UltraFastYT.lnk') -TargetPath $ultrafastytExe -WorkingDirectory $destBin
    } elseif (-not $NoDesktop) {
        Write-Warning 'Desktop folder could not be resolved, desktop shortcut skipped.'
    }

    $programsDir = Get-ShortcutDirectory 'Programs'
    if (-not $programsDir -and $env:APPDATA) {
        $programsDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
    }
    if ($programsDir) {
        New-Item -ItemType Directory -Path $programsDir -Force | Out-Null
        New-AppShortcut -ShortcutPath (Join-Path $programsDir 'UltraFastYT.lnk') -TargetPath $ultrafastytExe -WorkingDirectory $destBin
        $legacyDir = Join-Path $programsDir 'RustYouTubeMusic'
        Remove-Item -LiteralPath (Join-Path $legacyDir 'UltraFastYT.lnk') -Force -ErrorAction SilentlyContinue
        if ((Test-Path -LiteralPath $legacyDir -PathType Container) -and
            -not (Get-ChildItem -LiteralPath $legacyDir -Force | Select-Object -First 1)) {
            Remove-Item -LiteralPath $legacyDir -Force
        }
    }

    $uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\RustYouTubeMusic'
    if (-not (Test-Path -LiteralPath $uninstallKey)) { New-Item -Path $uninstallKey -Force | Out-Null }
    $registration = @{
        DisplayName = 'UltraFastYT'
        DisplayVersion = $Version
        Publisher = 'yebisu'
        DisplayIcon = "$ultrafastytExe,0"
        InstallLocation = $InstallDir
        UninstallString = 'powershell.exe -NoProfile -ExecutionPolicy Bypass -File "{0}" -InstallDir "{1}"' -f (Join-Path $InstallDir 'uninstall.ps1'), $InstallDir
    }
    foreach ($name in $registration.Keys) {
        New-ItemProperty -LiteralPath $uninstallKey -Name $name -Value $registration[$name] -PropertyType String -Force | Out-Null
    }
    foreach ($name in @('NoModify', 'NoRepair')) {
        New-ItemProperty -LiteralPath $uninstallKey -Name $name -Value 1 -PropertyType DWord -Force | Out-Null
    }
}

function Invoke-StagedUpdate([string]$InstallDir, [string]$Stage, [ref]$KeepStage) {
    Assert-UpdateStage $InstallDir $Stage
    $bin = Join-Path $InstallDir 'bin'
    if (-not (Test-Path -LiteralPath $bin)) { New-Item -ItemType Directory -Path $bin | Out-Null }
    Assert-UpdateDirectory $bin
    $backup = Join-Path $Stage 'rollback'
    New-Item -ItemType Directory -Path $backup | Out-Null
    New-Item -ItemType Directory -Path (Join-Path $backup 'bin') | Out-Null
    $files = @('bin\UltraFastYT.exe', 'bin\rytm.cmd', 'bin\ryt.cmd', 'bin\rytm.exe', 'bin\ryt.exe',
               'uninstall.ps1', 'README.md', 'README.ja.md', 'LICENSE', 'THIRD_PARTY_NOTICES.md')
    $plan = foreach ($name in $files) {
        $source = Join-Path $Stage $name
        $target = Join-Path $InstallDir $name
        $saved = Join-Path $backup $name
        $copy = $name -notin @('bin\rytm.exe', 'bin\ryt.exe') -and (Test-UpdateFile $Stage $source)
        if (-not $copy) {
            if ($name -in @('bin\UltraFastYT.exe', 'bin\rytm.cmd', 'uninstall.ps1')) { throw "Missing staged file: $name" }
            if ($name -notin @('bin\rytm.exe', 'bin\ryt.exe', 'bin\ryt.cmd')) { continue }
        }
        $exists = Test-UpdateFile $InstallDir $target
        if ($exists) {
            Copy-Item -LiteralPath $target -Destination $saved -Force
        } elseif (-not $copy) { continue }
        [pscustomobject]@{ Source = $source; Target = $target; Saved = $saved; Exists = $exists
                           Copy = $copy; Binary = $name.StartsWith('bin\') }
    }

    Stop-RunningAppProcesses
    $attempted = [Collections.Stack]::new()
    $registering = $false
    try {
        foreach ($file in $plan) {
            $limit = if ($file.Binary -and $file.Copy) { 3 } else { 1 }
            for ($attempt = 1; $attempt -le $limit; $attempt++) {
                $present = Test-UpdateFile $InstallDir $file.Target
                if ($attempt -eq 1) {
                    if ($present -ne $file.Exists) { throw "File changed during update: $($file.Target)" }
                    $attempted.Push($file)
                }
                try {
                    if ($file.Copy) {
                        Copy-Item -LiteralPath $file.Source -Destination $file.Target -Force
                    } else {
                        Remove-Item -LiteralPath $file.Target -Force
                    }
                    break
                } catch {
                    if ($attempt -eq $limit) { throw }
                    Stop-RunningAppProcesses
                    Start-Sleep -Milliseconds 750
                }
            }
        }
        $registering = $true
        Register-Installation $bin
    } catch {
        $failure = $_
        $notice = if ($registering) { ' PATH, shortcuts and registry entries may be partially updated. Check them before retrying.' }
        $KeepStage.Value = $true
        $errors = foreach ($file in $attempted) {
            try {
                $present = Test-UpdateFile $InstallDir $file.Target
                if ($file.Exists) {
                    Assert-UpdateDirectory $Stage
                    if (-not (Test-UpdateFile $backup $file.Saved)) { throw "Missing backup: $($file.Saved)" }
                    Copy-Item -LiteralPath $file.Saved -Destination $file.Target -Force
                } elseif ($present) {
                    Remove-Item -LiteralPath $file.Target -Force
                }
            } catch {
                $reason = $_.Exception.Message
                $action = if ($file.Exists) {
                    $available = try {
                        Assert-UpdateStage $InstallDir $Stage
                        Test-UpdateFile $backup $file.Saved
                    } catch { $false }
                    if ($available) {
                        "verify and copy '$($file.Saved)' to '$($file.Target)'"
                    } else {
                        "backup missing or unsafe at '$($file.Saved)', restore '$($file.Target)' from a trusted previous release"
                    }
                } else {
                    "verify and remove the newly added '$($file.Target)'"
                }
                "$reason (after closing UltraFastYT, $action)"
            }
        }
        if ($errors) {
            throw "Update failed: $failure. Rollback incomplete: $($errors -join '; '). Check remaining backups in $backup.$notice"
        }
        $KeepStage.Value = $false
        if ($registering) { throw "Registration failed: $failure. File changes rolled back.$notice" }
        throw
    }
}

function Remove-UpdateStage([string]$InstallDir, [string]$Stage) {
    Assert-UpdateStage $InstallDir $Stage
    $pending = [Collections.Stack]::new()
    $pending.Push($Stage)
    while ($pending.Count) {
        foreach ($child in Get-ChildItem -LiteralPath $pending.Pop() -Force) {
            if ($child.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Unsafe staging entry: $child" }
            if ($child.PSIsContainer) { $pending.Push($child.FullName) }
        }
    }
    Remove-Item -LiteralPath $Stage -Recurse -Force
}

$InstallDir = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($InstallDir)
$InstallDir = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\')
if ($InstallDir -eq ([IO.Path]::GetPathRoot("$InstallDir\")).TrimEnd('\')) {
    throw "Choose an installation directory below the drive or share root: $InstallDir"
}

if ($Uninstall) {
    $script = Join-Path $InstallDir 'uninstall.ps1'
    if (-not (Test-Path -LiteralPath $script -PathType Leaf) -and $PSScriptRoot) {
        $script = Join-Path $PSScriptRoot 'uninstall.ps1'
    }
    if (Test-Path -LiteralPath $script -PathType Leaf) {
        & $script -InstallDir $InstallDir
    } elseif ($Local -or $SourceDir -or $Archive) {
        throw 'A local uninstall.ps1 could not be found.'
    } else {
        $script = Join-Path ([IO.Path]::GetTempPath()) ('rytm-uninstall-' + [Guid]::NewGuid().ToString('N') + '.ps1')
        try {
            $Version = Resolve-ReleaseVersion -Requested $Version
            Invoke-WebRequest -UseBasicParsing -Uri "$RepoUrl/releases/download/v$Version/uninstall.ps1" -OutFile $script
            Unblock-File -LiteralPath $script
            & $script -InstallDir $InstallDir
        } finally {
            Remove-Item -LiteralPath $script -Force -ErrorAction SilentlyContinue
        }
    }
    return
}

$localMode = $Local -or $SourceDir
$useRepoBuild = $Local -and -not $SourceDir
if ($Archive -and $localMode) { throw 'Use either -Archive or -Local/-SourceDir.' }
$repoRoot = $null
$repoCandidates = @((Get-Location).ProviderPath)
if ($PSScriptRoot) { $repoCandidates = @($PSScriptRoot, (Split-Path -Parent $PSScriptRoot)) + $repoCandidates }
if ($SourceDir) {
    $SourceDir = (Resolve-Path -LiteralPath $SourceDir).ProviderPath
    $repoCandidates = @($SourceDir) + $repoCandidates
}
foreach ($candidate in $repoCandidates) {
    if ($candidate -and (Test-Path -LiteralPath (Join-Path $candidate 'Cargo.toml') -PathType Leaf) -and
        (Test-Path -LiteralPath (Join-Path $candidate 'scripts\shims\rytm.cmd') -PathType Leaf)) {
        $repoRoot = $candidate
        break
    }
}

New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
Assert-UpdateDirectory $InstallDir
$keepStage = $false
$stage = Join-Path $InstallDir ('.staging-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage | Out-Null
$destBin = Join-Path $InstallDir 'bin'

try {
    if ($localMode) {
        if (-not $SourceDir) {
            if (-not $repoRoot) { throw 'Run -Local from the repository or specify -SourceDir.' }
            $SourceDir = Join-Path $repoRoot 'target\release'
        }
        $payload = $SourceDir
    } else {
        if ($Archive) {
            $zipPath = (Resolve-Path -LiteralPath $Archive).ProviderPath
            if ($Version -eq 'latest' -and [IO.Path]::GetFileName($zipPath) -match '^(?:RustYouTubeMusic|UltraFastYT)-v(.+)-(?:windows-x86_64|x86_64-pc-windows-msvc)(?:-musiconly)?\.zip$') {
                $Version = $Matches[1]
            }
        } else {
            $Version = Resolve-ReleaseVersion -Requested $Version
            $suffix = if ($MusicOnly) { '-musiconly' } else { '' }
            $zipName = "UltraFastYT-v$Version-windows-x86_64$suffix.zip"
            $downloadBase = "$RepoUrl/releases/download/v$Version"
            $zipPath = Join-Path $stage $zipName
            $sumsPath = Join-Path $stage 'SHA256SUMS.txt'
            Invoke-WebRequest -UseBasicParsing -Uri "$downloadBase/$zipName" -OutFile $zipPath
            Invoke-WebRequest -UseBasicParsing -Uri "$downloadBase/SHA256SUMS.txt" -OutFile $sumsPath
            Test-Sha256Sum -FilePath $zipPath -SumsFilePath $sumsPath
            Write-Host 'SHA256 verified.'
        }
        $payload = Join-Path $stage 'unpacked'
        Expand-Archive -LiteralPath $zipPath -DestinationPath $payload
        if (-not (Test-Path -LiteralPath (Join-Path $payload 'bin\UltraFastYT.exe') -PathType Leaf)) {
            $nested = Get-ChildItem -LiteralPath $payload -Directory | Where-Object {
                Test-Path -LiteralPath (Join-Path $_.FullName 'bin\UltraFastYT.exe') -PathType Leaf
            } | Select-Object -First 1
            if ($nested) { $payload = $nested.FullName }
        }
    }

    $srcBin = $payload
    if (Test-Path -LiteralPath (Join-Path $payload 'bin\UltraFastYT.exe') -PathType Leaf) {
        $srcBin = Join-Path $payload 'bin'
    }
    $srcExe = Join-Path $srcBin 'UltraFastYT.exe'
    if (-not (Test-Path -LiteralPath $srcExe -PathType Leaf)) { throw "UltraFastYT.exe was not found at $srcExe" }

    if ($Version -eq 'latest' -and $localMode -and $repoRoot) {
        $manifest = Get-Content -LiteralPath (Join-Path $repoRoot 'Cargo.toml') -Raw
        if ($manifest -match '(?m)^\[workspace\.package\][^\S\r\n]*\r?\n[^\[]*?^version\s*=\s*"([^"]+)"') {
            $Version = $Matches[1]
        }
    }
    if ($Version -eq 'latest') {
        $Version = (Get-Item -LiteralPath $srcExe).VersionInfo.ProductVersion
        if (-not $Version) { $Version = 'unknown' }
    }
    $Version = $Version.Trim().TrimStart('v', 'V')

    $stagedBin = Join-Path $stage 'bin'
    New-Item -ItemType Directory -Path $stagedBin | Out-Null
    Copy-Item -LiteralPath $srcExe -Destination $stagedBin
    foreach ($shim in @('rytm.cmd', 'ryt.cmd')) {
        if ($MusicOnly -and $shim -eq 'ryt.cmd') { continue }
        $source = Join-Path $srcBin $shim
        if ($repoRoot -and $localMode -and ($useRepoBuild -or -not (Test-Path -LiteralPath $source -PathType Leaf))) {
            $source = Join-Path $repoRoot "scripts\shims\$shim"
        }
        if (Test-Path -LiteralPath $source -PathType Leaf) {
            Copy-Item -LiteralPath $source -Destination $stagedBin
        } elseif ($shim -eq 'rytm.cmd') {
            throw 'The payload does not contain rytm.cmd.'
        }
    }

    foreach ($file in @('uninstall.ps1', 'README.md', 'README.ja.md', 'LICENSE', 'THIRD_PARTY_NOTICES.md')) {
        $source = Join-Path $payload $file
        if ($repoRoot -and -not (Test-Path -LiteralPath $source -PathType Leaf)) {
            $source = if ($file -eq 'uninstall.ps1') { Join-Path $repoRoot "scripts\$file" } else { Join-Path $repoRoot $file }
        }
        if ($file -eq 'uninstall.ps1' -and $PSScriptRoot -and -not (Test-Path -LiteralPath $source -PathType Leaf)) {
            $source = Join-Path $PSScriptRoot $file
        }
        if (Test-Path -LiteralPath $source -PathType Leaf) {
            Copy-Item -LiteralPath $source -Destination $stage
        } elseif ($file -eq 'uninstall.ps1') {
            throw 'uninstall.ps1 was not found in the package or repository.'
        }
    }

    Invoke-StagedUpdate $InstallDir $stage ([ref]$keepStage)
} finally {
    if (-not $keepStage) {
        try { Remove-UpdateStage $InstallDir $stage } catch { Write-Warning "Could not clean up $stage. $_" }
    }
}

Write-Host "UltraFastYT v$Version installed in $destBin."
