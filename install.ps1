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

function Get-Sha256Hex([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

# The release zip carries the voice workers and the TinyASR, Silero ONNX and
# Silero GGUF models under voice\. The French TinyASR model (fr-de.tzf) is not
# part of the zip; speech models are downloaded in Settings -> Listening.
$VoiceFiles = @('tinyasr-worker.exe', 'espeak-ng-worker.exe', 'transcribe-worker.exe', 'en-ru-uk.tzf', 'silero_vad.onnx', 'silero-vad-v6.2-F32.gguf')
$VoiceModelHashes = @{
    'en-ru-uk.tzf' = '78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69'
    'silero_vad.onnx' = 'f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31'
    'silero-vad-v6.2-F32.gguf' = '0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6'
}
$VoiceModelSizes = @{
    'en-ru-uk.tzf' = 38257705
    'silero_vad.onnx' = 2204103
    'silero-vad-v6.2-F32.gguf' = 1241056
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

# Check the voice files before copying anything, so an incomplete release
# folder fails with one clear reason.
$SourceVoice = Join-Path $SourceDir 'voice'
$HasSourceVoice = Test-Path -LiteralPath $SourceVoice -PathType Container
if ($Prebuilt -and -not $HasSourceVoice) {
    if (Test-Path -LiteralPath $SourceVoice -PathType Leaf) {
        throw "The release folder is incomplete: $SourceVoice is a file, not a folder. Restore the voice folder from the Windows zip and run install.ps1 again."
    }
    throw "The release folder is incomplete: the voice folder is missing at $SourceVoice. Download the full Windows zip again, or run install.ps1 from the folder that holds install.ps1 and voice\."
}
$CopyVoice = $Prebuilt -or $HasSourceVoice
if ($CopyVoice) {
    $missing = @()
    foreach ($name in $VoiceFiles) {
        if (-not (Test-Path -LiteralPath (Join-Path $SourceVoice $name) -PathType Leaf)) {
            $missing += "voice\$name"
        }
    }
    if ($missing.Count -gt 0) {
        throw "The voice folder is incomplete at ${SourceVoice}: missing $($missing -join ', '). Download the full Windows zip again, or remove the partial voice folder and run install.ps1 from the release zip."
    }
    foreach ($name in $VoiceFiles) {
        $from = Join-Path $SourceVoice $name
        $size = (Get-Item -LiteralPath $from).Length
        if ($size -le 0) {
            throw "voice\$name is empty (0 bytes). The zip is damaged or incomplete; download the Windows zip again."
        }
        if ($VoiceModelSizes.ContainsKey($name) -and $size -ne $VoiceModelSizes[$name]) {
            throw "voice\$name has the wrong size ($size bytes; expected $($VoiceModelSizes[$name])). The zip is damaged or incomplete; download the Windows zip again."
        }
        if ($VoiceModelHashes.ContainsKey($name)) {
            $hash = Get-Sha256Hex $from
            if ($hash -ne $VoiceModelHashes[$name]) {
                throw "voice\$name failed its SHA-256 check (got $hash, expected $($VoiceModelHashes[$name])). The zip is damaged or changed; download the Windows zip again."
            }
        }
    }
} else {
    Write-Host 'Voice files: this source install has no voice folder, so the workers and voice models are not copied. Build them (transcribe-worker needs CMake and a C++ compiler) and pass their paths to jarvis-host.exe, or use the Windows release zip.'
}

$VoiceDir = Join-Path $InstallDir 'voice'
if ($CopyVoice -and (Test-Path -LiteralPath $VoiceDir -PathType Leaf)) {
    throw "$VoiceDir exists as a file, not a folder. Remove it and run install.ps1 again."
}
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
foreach ($name in $Binaries) {
    $from = Join-Path $ReleaseDir $name
    $to = Join-Path $InstallDir $name
    if ([IO.Path]::GetFullPath($from) -ne [IO.Path]::GetFullPath($to)) {
        try {
            Copy-Item -LiteralPath $from -Destination $to -Force -ErrorAction Stop
        } catch {
            throw "Could not install $to : $($_.Exception.Message). Close Jarvis Settings, jarvis-host, Echo (desktop-agent.exe) and any voice workers using it, then run install.ps1 again."
        }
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
    @{ Name = 'SILERO-VAD-LICENSE'; Candidates = @('SILERO-VAD-LICENSE', 'packaging\licenses\SILERO-VAD-LICENSE') },
    @{ Name = 'SBOM.md'; Candidates = @('SBOM.md', 'docs\SBOM.md') },
    @{ Name = 'APACHE-2.0-LICENSE'; Candidates = @('APACHE-2.0-LICENSE', 'packaging\licenses\APACHE-2.0-LICENSE') },
    @{ Name = 'CC-BY-4.0-LICENSE'; Candidates = @('CC-BY-4.0-LICENSE', 'packaging\licenses\CC-BY-4.0-LICENSE') },
    @{ Name = 'TRANSCRIBE-CPP-LICENSE'; Candidates = @('TRANSCRIBE-CPP-LICENSE', 'packaging\licenses\TRANSCRIBE-CPP-LICENSE') }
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
        try {
            Copy-Item -LiteralPath $from -Destination $to -Force -ErrorAction Stop
        } catch {
            throw "Could not copy $name to ${to}: $($_.Exception.Message). Close any program using it, then run install.ps1 again."
        }
    }
}

# Copy the voice files beside the programs so jarvis-host.exe can find them.
if ($CopyVoice) {
    New-Item -ItemType Directory -Force -Path $VoiceDir | Out-Null
    foreach ($name in $VoiceFiles) {
        $from = Join-Path $SourceVoice $name
        $to = Join-Path $VoiceDir $name
        if ([IO.Path]::GetFullPath($from) -ne [IO.Path]::GetFullPath($to)) {
            try {
                Copy-Item -LiteralPath $from -Destination $to -Force -ErrorAction Stop
            } catch {
                throw "Could not copy voice\$name to ${to}: $($_.Exception.Message). Close jarvis-host.exe or any voice worker using it, then run install.ps1 again."
            }
        }
        if (-not (Test-Path -LiteralPath $to -PathType Leaf)) {
            throw "voice\$name was not copied to $to. Check free disk space and permissions, then run install.ps1 again."
        }
        $sourceSize = (Get-Item -LiteralPath $from).Length
        $copiedSize = (Get-Item -LiteralPath $to).Length
        if ($copiedSize -ne $sourceSize) {
            Remove-Item -LiteralPath $to -Force -ErrorAction SilentlyContinue
            throw "voice\$name copied to $to has size $copiedSize bytes, expected $sourceSize. The bad copy was removed; check free disk space and run install.ps1 again."
        }
        if ($VoiceModelHashes.ContainsKey($name)) {
            $hash = Get-Sha256Hex $to
            if ($hash -ne $VoiceModelHashes[$name]) {
                Remove-Item -LiteralPath $to -Force -ErrorAction SilentlyContinue
                throw "voice\$name copied to $to failed its SHA-256 check (got $hash, expected $($VoiceModelHashes[$name])). The bad copy was removed; run install.ps1 again."
            }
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
try {
    $shortcut.Save()
} catch {
    throw "Could not create the Start menu shortcut at ${ShortcutPath}: $($_.Exception.Message). Close any program using it, then run install.ps1 again."
}
Write-Host "  installed $ShortcutPath"

Write-Host ''
Write-Host 'Jarvis is installed.'
Write-Host 'Start Jarvis Settings from the Start menu, or run:'
Write-Host "  $(Quote-Arg (Join-Path $InstallDir 'jarvis-settings.exe'))"
Write-Host 'For troubleshooting, add --open to use the default browser instead of the window.'
Write-Host "Programs are in $InstallDir."
Write-Host "Your settings and models stay in $env:APPDATA\Jarvis and $(Join-Path $InstallDir 'models')."
if ($CopyVoice) {
    Write-Host "Voice host files (TinyASR, eSpeak and transcribe.cpp workers, the TinyASR and Silero models; no French TinyASR model) are in $VoiceDir."
} else {
    Write-Host 'Voice host files were not copied: build the workers or use a release zip, then pass their paths to jarvis-host.exe.'
}
Write-Host 'Echo desktop agent is included and OFF by default.'
Write-Host 'Turn on Settings -> Echo, pick a brain and download its model, then start:'
Write-Host "  $(Quote-Arg (Join-Path $InstallDir 'desktop-agent.exe')) serve"
