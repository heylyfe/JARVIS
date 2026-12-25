# Remove the Jarvis programs and Start menu shortcut installed by install.ps1.
# Settings and models are left alone. Safe to run more than once.
$ErrorActionPreference = 'Stop'

$InstallDir = Join-Path $env:LOCALAPPDATA 'Jarvis'

foreach ($name in @('jarvis-settings.exe', 'jarvis-settings-window.exe', 'jarvis-host.exe', 'jarvis-pill-demo.exe', 'README.txt')) {
    $path = Join-Path $InstallDir $name
    if (Test-Path -LiteralPath $path) {
        Remove-Item -LiteralPath $path -Force
        Write-Host "Removed $path"
    } else {
        Write-Host "Not installed: $path"
    }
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

Write-Host ''
Write-Host 'Kept your settings and models:'
Write-Host "  $(Join-Path $env:APPDATA 'Jarvis')"
Write-Host "  $(Join-Path $InstallDir 'models')"
