# Remove the Jarvis programs, Start menu shortcut, notices and runtime files
# installed or written by the new features. Your settings, API key and models
# are left alone. Safe to run more than once.
$ErrorActionPreference = 'Stop'

$InstallDir = Join-Path $env:LOCALAPPDATA 'Jarvis'
$SettingsDir = Join-Path $env:APPDATA 'Jarvis'

$Items = @(
    'jarvis-settings.exe', 'jarvis-settings-window.exe', 'jarvis-host.exe',
    'jarvis-pill-demo.exe', 'desktop-agent.exe',
    'README.txt', 'ECHO-LICENSE', 'ECHO-GATE-LICENSE', 'THIRD_PARTY.md', 'ECHO.md',
    'TINYASR-LICENSE', 'ESPEAK-NG-LICENSE', 'SILERO-VAD-LICENSE'
)
foreach ($name in $Items) {
    $path = Join-Path $InstallDir $name
    if (Test-Path -LiteralPath $path) {
        Remove-Item -LiteralPath $path -Force
        Write-Host "Removed $path"
    } else {
        Write-Host "Not installed: $path"
    }
}

$VoiceDir = Join-Path $InstallDir 'voice'
if (Test-Path -LiteralPath $VoiceDir -PathType Container) {
    try {
        Remove-Item -LiteralPath $VoiceDir -Recurse -Force -ErrorAction Stop
    } catch {
        throw "Could not remove the voice folder ${VoiceDir}: $($_.Exception.Message). Close jarvis-host.exe or any voice worker that is still running, then run uninstall.ps1 again."
    }
    if (Test-Path -LiteralPath $VoiceDir) {
        throw "The voice folder $VoiceDir is still there after removing it. Close jarvis-host.exe or any voice worker that is still running, then run uninstall.ps1 again."
    }
    Write-Host "Removed $VoiceDir"
} elseif (Test-Path -LiteralPath $VoiceDir -PathType Leaf) {
    Remove-Item -LiteralPath $VoiceDir -Force
    Write-Host "Removed $VoiceDir"
} else {
    Write-Host "Not installed: $VoiceDir"
}

$ProgramsDir = [Environment]::GetFolderPath('Programs')
if (-not $ProgramsDir) {
    $ProgramsDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
}
$ShortcutPath = Join-Path $ProgramsDir 'Jarvis Settings.lnk'
if (Test-Path -LiteralPath $ShortcutPath) {
    Remove-Item -LiteralPath $ShortcutPath -Force
    Write-Host "Removed $ShortcutPath"
} else {
    Write-Host "Not installed: $ShortcutPath"
}

# Runtime files written by the new features in the Jarvis settings folder.
foreach ($name in @('voice-timers.json', 'echo-jobs.json', 'desktop-agent.json', 'pill-events.jsonl', 'engine.log', 'settings.json.lock')) {
    $path = Join-Path $SettingsDir $name
    if (Test-Path -LiteralPath $path) {
        Remove-Item -LiteralPath $path -Force
        Write-Host "Removed $path"
    }
}
if (Test-Path -LiteralPath $SettingsDir -PathType Container) {
    Get-ChildItem -LiteralPath $SettingsDir -Filter 'control-*.json' -File -ErrorAction SilentlyContinue | ForEach-Object {
        Remove-Item -LiteralPath $_.FullName -Force
        Write-Host "Removed $($_.FullName)"
    }
}
$EchoDir = Join-Path $SettingsDir 'echo'
if (Test-Path -LiteralPath $EchoDir -PathType Container) {
    Remove-Item -LiteralPath $EchoDir -Recurse -Force
    Write-Host "Removed $EchoDir"
}

# Remove the build output created by install.ps1 when it built from source.
$BuildDir = Join-Path $InstallDir 'target'
if (Test-Path -LiteralPath $BuildDir -PathType Container) {
    Remove-Item -LiteralPath $BuildDir -Recurse -Force
    Write-Host "Removed $BuildDir"
}

# Remove this script when it runs from the install folder.
$Self = Join-Path $InstallDir 'uninstall.ps1'
if (Test-Path -LiteralPath $Self) {
    Remove-Item -LiteralPath $Self -Force -ErrorAction SilentlyContinue
    Write-Host "Removed $Self"
}

# Leave nothing behind in the install folder when models were not kept there.
if ((Test-Path -LiteralPath $InstallDir -PathType Container) -and
    -not (Get-ChildItem -LiteralPath $InstallDir -Force | Select-Object -First 1)) {
    Remove-Item -LiteralPath $InstallDir -Force
    Write-Host "Removed $InstallDir"
}

Write-Host ''
Write-Host 'Kept your settings, API key and models:'
Write-Host "  $SettingsDir"
Write-Host "  $(Join-Path $InstallDir 'models')"
