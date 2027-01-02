# Remove the Jarvis programs, Start menu shortcut, notices, voice folder and
# runtime files. Your settings, API key, models and any partial model downloads
# are left alone. Safe to run more than once. If a JARVIS program is still
# running, uninstall.ps1 removes what it can, names the locked items and asks
# you to close JARVIS and run it again.
$ErrorActionPreference = 'Stop'

$InstallDir = Join-Path $env:LOCALAPPDATA 'Jarvis'
$SettingsDir = Join-Path $env:APPDATA 'Jarvis'
$Failures = New-Object System.Collections.ArrayList

function Add-Failure([string]$Path) {
    [void]$Failures.Add($Path)
}

function Remove-One([string]$Path) {
    if (Test-Path -LiteralPath $Path) {
        try {
            Remove-Item -LiteralPath $Path -Force -ErrorAction Stop
            Write-Host "Removed $Path"
        } catch {
            Write-Host "Could not remove $Path : $($_.Exception.Message)"
            Add-Failure $Path
        }
    } else {
        Write-Host "Not installed: $Path"
    }
}

function Remove-Tree([string]$Path, [string]$What) {
    try {
        Remove-Item -LiteralPath $Path -Recurse -Force -ErrorAction Stop
        if (Test-Path -LiteralPath $Path) {
            throw "The folder is still there after removing it."
        }
        Write-Host "Removed $Path"
    } catch {
        Write-Host "Could not remove ${What} ${Path}: $($_.Exception.Message)"
        Add-Failure $Path
    }
}

$Items = @(
    'jarvis-settings.exe', 'jarvis-settings-window.exe', 'jarvis-host.exe',
    'jarvis-pill-demo.exe', 'desktop-agent.exe',
    'README.txt', 'ECHO-LICENSE', 'ECHO-GATE-LICENSE', 'THIRD_PARTY.md', 'ECHO.md',
    'TINYASR-LICENSE', 'ESPEAK-NG-LICENSE', 'SILERO-VAD-LICENSE', 'APACHE-2.0-LICENSE',
    'CC-BY-4.0-LICENSE', 'TRANSCRIBE-CPP-LICENSE', 'SBOM.md'
)
foreach ($name in $Items) {
    Remove-One (Join-Path $InstallDir $name)
}

$VoiceDir = Join-Path $InstallDir 'voice'
if (Test-Path -LiteralPath $VoiceDir -PathType Container) {
    Remove-Tree $VoiceDir 'the voice folder'
} elseif (Test-Path -LiteralPath $VoiceDir) {
    Remove-One $VoiceDir
} else {
    Write-Host "Not installed: $VoiceDir"
}

$ProgramsDir = [Environment]::GetFolderPath('Programs')
if (-not $ProgramsDir) {
    $ProgramsDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
}
$ShortcutPath = Join-Path $ProgramsDir 'Jarvis Settings.lnk'
Remove-One $ShortcutPath

# Runtime files written by the new features in the Jarvis settings folder,
# including the rotated log backups.
foreach ($name in @('voice-timers.json', 'echo-jobs.json', 'desktop-agent.json', 'pill-events.jsonl', 'engine.log', 'jarvis-window.log')) {
    $path = Join-Path $SettingsDir $name
    if (Test-Path -LiteralPath $path) {
        Remove-One $path
    }
}
if (Test-Path -LiteralPath $SettingsDir -PathType Container) {
    foreach ($pattern in @('pill-events.jsonl.*', 'engine.log.*', 'engine-*.log*')) {
        Get-ChildItem -LiteralPath $SettingsDir -Filter $pattern -File -ErrorAction SilentlyContinue | ForEach-Object {
            Remove-One $_.FullName
        }
    }
}

# A stale empty settings.json.lock is removed; a lock held by a running host or
# settings server is kept so two writers cannot use different lock files.
$LockPath = Join-Path $SettingsDir 'settings.json.lock'
if (Test-Path -LiteralPath $LockPath) {
    $inUse = $false
    try {
        $stream = [IO.File]::Open($LockPath, [IO.FileMode]::Open, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
        $stream.Close()
    } catch {
        $inUse = $true
    }
    if ($inUse) {
        Write-Host "Kept $LockPath because JARVIS is still using it. Close JARVIS and run uninstall.ps1 again."
    } else {
        Remove-One $LockPath
    }
}

if (Test-Path -LiteralPath $SettingsDir -PathType Container) {
    Get-ChildItem -LiteralPath $SettingsDir -Filter 'control-*.json' -File -ErrorAction SilentlyContinue | ForEach-Object {
        Remove-One $_.FullName
    }
}
$EchoDir = Join-Path $SettingsDir 'echo'
if (Test-Path -LiteralPath $EchoDir -PathType Container) {
    Remove-Tree $EchoDir 'the Echo history folder'
}

# Remove the build output created by install.ps1 when it built from source.
$BuildDir = Join-Path $InstallDir 'target'
if (Test-Path -LiteralPath $BuildDir -PathType Container) {
    Remove-Tree $BuildDir 'the build folder'
}

# Only remove this script and the empty install folder when nothing failed.
# If a program was still running, keep uninstall.ps1 so it can be run again.
$Self = Join-Path $InstallDir 'uninstall.ps1'
if ($Failures.Count -eq 0) {
    if (Test-Path -LiteralPath $Self) {
        try {
            Remove-Item -LiteralPath $Self -Force -ErrorAction Stop
            Write-Host "Removed $Self"
        } catch {
            Write-Host "Could not remove $Self : $($_.Exception.Message)"
            Add-Failure $Self
        }
    }
    if ((Test-Path -LiteralPath $InstallDir -PathType Container) -and
        -not (Get-ChildItem -LiteralPath $InstallDir -Force | Select-Object -First 1)) {
        try {
            Remove-Item -LiteralPath $InstallDir -Force -ErrorAction Stop
            Write-Host "Removed $InstallDir"
        } catch {
            # An almost-empty folder is harmless; report only real removal failures.
        }
    }
}

Write-Host ''
Write-Host 'Kept your settings, API key, models and any partial downloads:'
Write-Host "  $SettingsDir"
Write-Host "  $(Join-Path $InstallDir 'models')"

if ($Failures.Count -gt 0) {
    Write-Host ''
    Write-Host 'Some items could not be removed because a JARVIS program is still running or a file is locked:'
    foreach ($path in $Failures) {
        Write-Host "  $path"
    }
    Write-Host 'Close jarvis-host.exe, JARVIS Settings, Echo (desktop-agent.exe) and any voice workers (tinyasr-worker.exe, espeak-ng-worker.exe, transcribe-worker.exe), then run uninstall.ps1 again.'
    exit 1
}
