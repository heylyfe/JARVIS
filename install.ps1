# Install Jarvis on Windows: copy the release programs (or build them from
# source), put them in %LOCALAPPDATA%\Jarvis, and add a Start menu shortcut
# that opens the settings screen. Safe to run more than once. Settings and
# models are kept in %APPDATA%\Jarvis and %LOCALAPPDATA%\Jarvis\models.
# The Echo desktop agent starts from the same %APPDATA%\Jarvis folder and
# stays off until Settings -> Echo is switched on.
$ErrorActionPreference = 'Stop'

$InstallDir = Join-Path $env:LOCALAPPDATA 'Jarvis'
$SourceDir = $PSScriptRoot
$Binaries = @('jarvis-settings.exe', 'jarvis-settings-window.exe', 'jarvis-host.exe', 'jarvis-pill-demo.exe', 'desktop-agent.exe')

function Quote-Arg([string]$Value) {
    if ($Value -match '[\s"]') { return '"' + ($Value -replace '"', '\"') + '"' }
    return $Value
}

$Prebuilt = $true
foreach ($name in $Binaries) {
    if (-not (Test-Path -LiteralPath (Join-Path $SourceDir $name) -PathType Leaf)) {
        $Prebuilt = $false
    }
}

if ($Prebuilt) {
    Write-Host "Installing the prebuilt programs from $SourceDir..."
    $ReleaseDir = $SourceDir
} else {
    $settingsManifest = Join-Path $SourceDir 'jarvis\apps\jarvis-settings\Cargo.toml'
    $windowManifest = Join-Path $SourceDir 'jarvis\apps\jarvis-window\Cargo.toml'
    $hostManifest = Join-Path $SourceDir 'jarvis\apps\jarvis-host\Cargo.toml'
    $pillManifest = Join-Path $SourceDir 'jarvis\apps\jarvis-pill\Cargo.toml'
    $agentManifest = Join-Path $SourceDir 'echo\apps\desktop-agent\Cargo.toml'
    if (-not (Test-Path -LiteralPath $settingsManifest -PathType Leaf)) {
        throw "No prebuilt programs and no source tree were found in $SourceDir. Run install.ps1 from the release zip or the repository root."
    }

    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if (-not $cargo) {
        $fallback = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
        if (Test-Path -LiteralPath $fallback -PathType Leaf) { $cargo = $fallback }
    }
    if (-not $cargo) {
        throw @"
Rust is not installed, so Jarvis cannot be built from source.
Install Rust from https://rustup.rs, open a new PowerShell window, and run install.ps1 again.
Or download a release zip, which already holds the built programs.
"@
    }
    $cargoExe = if ($cargo -is [string]) { $cargo } else { $cargo.Source }
    $rustcExe = Join-Path (Split-Path -Parent $cargoExe) 'rustc.exe'
    if (-not (Test-Path -LiteralPath $rustcExe -PathType Leaf)) { $rustcExe = 'rustc' }
    $rustVersion = (& $rustcExe --version) -replace '^rustc\s+([0-9]+\.[0-9]+).*$', '$1'
    if ($LASTEXITCODE -ne 0 -or -not $rustVersion) {
        throw "rustc could not be run. Install Rust from https://rustup.rs and run install.ps1 again."
    }
    $parts = $rustVersion.Split('.')
    if ([int]$parts[0] -lt 1 -or ([int]$parts[0] -eq 1 -and [int]$parts[1] -lt 85)) {
        throw "Rust 1.85 or newer is needed; found $rustVersion. Update it with: rustup update stable"
    }

    if (-not $env:CARGO_TARGET_DIR) {
        $env:CARGO_TARGET_DIR = Join-Path $SourceDir 'target'
    }
    $env:RUSTFLAGS = '-C target-feature=+crt-static'

    Write-Host 'Building jarvis-settings (release)...'
    & $cargoExe build --release --locked --manifest-path $settingsManifest
    if ($LASTEXITCODE -ne 0) { throw "Building jarvis-settings failed ($LASTEXITCODE)." }

    Write-Host 'Building jarvis-settings-window (release)...'
    & $cargoExe build --release --locked --manifest-path $windowManifest
    if ($LASTEXITCODE -ne 0) { throw "Building jarvis-settings-window failed ($LASTEXITCODE)." }

    Write-Host 'Building jarvis-host (release, native audio)...'
    & $cargoExe build --release --locked --manifest-path $hostManifest --features native-audio
    if ($LASTEXITCODE -ne 0) { throw "Building jarvis-host failed ($LASTEXITCODE)." }

    Write-Host 'Building jarvis-pill-demo (release)...'
    & $cargoExe build --release --locked --manifest-path $pillManifest
    if ($LASTEXITCODE -ne 0) { throw "Building jarvis-pill-demo failed ($LASTEXITCODE)." }

    Write-Host 'Building desktop-agent (release)...'
    & $cargoExe build --release --locked --manifest-path $agentManifest
    if ($LASTEXITCODE -ne 0) { throw "Building desktop-agent failed ($LASTEXITCODE)." }

    $ReleaseDir = Join-Path $env:CARGO_TARGET_DIR 'release'
    foreach ($name in $Binaries) {
        if (-not (Test-Path -LiteralPath (Join-Path $ReleaseDir $name) -PathType Leaf)) {
            throw "Build finished but $(Join-Path $ReleaseDir $name) was not found."
        }
    }
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
foreach ($name in $Binaries) {
    $from = Join-Path $ReleaseDir $name
    $to = Join-Path $InstallDir $name
    if ([IO.Path]::GetFullPath($from) -ne [IO.Path]::GetFullPath($to)) {
        Copy-Item -LiteralPath $from -Destination $to -Force
    }
    Write-Host "  installed $to"
}

# Keep the uninstaller, readme, licences and Echo guide beside the programs.
$Extras = @(
    @{ Name = 'uninstall.ps1'; Candidates = @('uninstall.ps1') },
    @{ Name = 'README.txt'; Candidates = @('README.txt') },
    @{ Name = 'ECHO-LICENSE'; Candidates = @('ECHO-LICENSE', 'echo\ECHO-LICENSE') },
    @{ Name = 'ECHO-GATE-LICENSE'; Candidates = @('ECHO-GATE-LICENSE', 'echo\third_party\echo-gate\LICENSE') },
    @{ Name = 'THIRD_PARTY.md'; Candidates = @('THIRD_PARTY.md', 'docs\THIRD_PARTY.md') },
    @{ Name = 'ECHO.md'; Candidates = @('ECHO.md', 'packaging\ECHO.md') },
    @{ Name = 'TINYASR-LICENSE'; Candidates = @('TINYASR-LICENSE', 'packaging\licenses\TINYASR-LICENSE') },
    @{ Name = 'ESPEAK-NG-LICENSE'; Candidates = @('ESPEAK-NG-LICENSE', 'packaging\licenses\ESPEAK-NG-LICENSE') },
    @{ Name = 'SILERO-VAD-LICENSE'; Candidates = @('SILERO-VAD-LICENSE', 'packaging\licenses\SILERO-VAD-LICENSE') }
)
foreach ($extra in $Extras) {
    $name = $extra.Name
    $from = $null
    foreach ($candidate in $extra.Candidates) {
        $path = Join-Path $SourceDir $candidate
        if (Test-Path -LiteralPath $path -PathType Leaf) { $from = $path; break }
    }
    if (-not $from) { continue }
    $to = Join-Path $InstallDir $name
    if ([IO.Path]::GetFullPath($from) -ne [IO.Path]::GetFullPath($to)) {
        Copy-Item -LiteralPath $from -Destination $to -Force
    }
}

# The release zip carries the voice workers and English TinyASR model under
# voice\. Copy them beside the programs so jarvis-host.exe can find them.
$VoiceFiles = @('tinyasr-worker.exe', 'espeak-ng-worker.exe', 'en-ru-uk.tzf', 'silero_vad.onnx')
$SourceVoice = Join-Path $SourceDir 'voice'
if (Test-Path -LiteralPath $SourceVoice -PathType Container) {
    $VoiceDir = Join-Path $InstallDir 'voice'
    New-Item -ItemType Directory -Force -Path $VoiceDir | Out-Null
    foreach ($name in $VoiceFiles) {
        $from = Join-Path $SourceVoice $name
        if (-not (Test-Path -LiteralPath $from -PathType Leaf)) { continue }
        $to = Join-Path $VoiceDir $name
        if ([IO.Path]::GetFullPath($from) -ne [IO.Path]::GetFullPath($to)) {
            Copy-Item -LiteralPath $from -Destination $to -Force
        }
        Write-Host "  installed $to"
    }
}

# Start menu shortcut: opens the native settings window and tray icon.
$ProgramsDir = [Environment]::GetFolderPath('Programs')
if (-not $ProgramsDir) {
    $ProgramsDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
}
New-Item -ItemType Directory -Force -Path $ProgramsDir | Out-Null
$ShortcutPath = Join-Path $ProgramsDir 'Jarvis Settings.lnk'
$shell = New-Object -ComObject WScript.Shell
$shortcut = $shell.CreateShortcut($ShortcutPath)
$shortcut.TargetPath = Join-Path $InstallDir 'jarvis-settings.exe'
$shortcut.Arguments = ''
$shortcut.WorkingDirectory = $InstallDir
$shortcut.Description = 'Open Jarvis settings and live Monitor'
$shortcut.Save()
Write-Host "  installed $ShortcutPath"

Write-Host ''
Write-Host 'Jarvis is installed.'
Write-Host 'Start Jarvis Settings from the Start menu, or run:'
Write-Host "  $(Quote-Arg (Join-Path $InstallDir 'jarvis-settings.exe'))"
Write-Host 'For troubleshooting, add --open to use the default browser instead of the window.'
Write-Host "Programs are in $InstallDir."
Write-Host "Your settings and models stay in $env:APPDATA\Jarvis and $(Join-Path $InstallDir 'models')."
Write-Host 'Voice host files (TinyASR/eSpeak workers and English model) are in the voice folder.'
Write-Host 'Echo desktop agent is included and OFF by default.'
Write-Host 'Turn on Settings -> Echo, pick a brain and download its model, then start:'
Write-Host "  $(Quote-Arg (Join-Path $InstallDir 'desktop-agent.exe')) serve"
