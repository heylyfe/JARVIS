# Downloads the pinned TinyASR English model and the two Silero VAD models and
# checks their size and SHA-256 before the release workflows stage them in both
# release zips. The French TinyASR model (fr-de.tzf) is not downloaded or
# shipped; speech models are downloaded in Settings -> Listening.
param(
    [Parameter(Mandatory = $true)]
    [string]$OutDir,
    # Test override: a list of @{ Name; Url; Sha256; Size } entries.
    [object[]]$Models = @()
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression

$PinnedModels = @(
    @{
        Name = 'en-ru-uk.tzf'
        Url = 'https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-ru-uk.tzf.gz'
        Sha256 = '78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69'
        Size = 38257705
    },
    @{
        Name = 'silero_vad.onnx'
        Url = 'https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/silero_vad.onnx.gz'
        Sha256 = 'f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31'
        Size = 2204103
    },
    @{
        Name = 'silero-vad-v6.2-F32.gguf'
        Url = 'https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/a9b2d61c20ae4ddf3644edb34969e8185a485448/silero-vad-v6.2-F32.gguf'
        Sha256 = '0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6'
        Size = 1241056
        Raw = $true
    }
)
$UsingPinned = $false
if (-not $Models -or $Models.Count -eq 0) {
    $Models = $PinnedModels
    $UsingPinned = $true
}

function Get-Sha256Hex([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Remove-FileOrThrow([string]$Path, [string]$Why) {
    if (-not (Test-Path -LiteralPath $Path)) { return }
    try {
        Remove-Item -LiteralPath $Path -Force -ErrorAction Stop
    } catch {
        throw "Could not remove $Path ($Why): $($_.Exception.Message). Close any program using it and run fetch-voice-models.ps1 again."
    }
}

$Curl = Get-Command curl.exe -ErrorAction SilentlyContinue
if (-not $Curl) { $Curl = Get-Command curl -ErrorAction SilentlyContinue }
if (-not $Curl) {
    throw "curl.exe was not found. Windows 10/11 includes curl.exe; install it or add it to PATH, then run fetch-voice-models.ps1 again."
}
$CurlPath = $Curl.Source
if (-not $CurlPath) { $CurlPath = $Curl.Path }

if (Test-Path -LiteralPath $OutDir -PathType Leaf) {
    throw "The output path $OutDir is a file, not a folder. Choose a folder path and run fetch-voice-models.ps1 again."
}
try {
    New-Item -ItemType Directory -Force -Path $OutDir -ErrorAction Stop | Out-Null
} catch {
    throw "Could not create the output folder ${OutDir}: $($_.Exception.Message). Check the path and permissions, then run again."
}

foreach ($model in $Models) {
    $name = [string]$model.Name
    $url = [string]$model.Url
    $expected = ([string]$model.Sha256).ToLowerInvariant()
    $expectedSize = 0
    if ($null -ne $model.Size -and "$($model.Size)" -ne '') {
        $expectedSize = [long]$model.Size
    }
    if (-not $name) { throw 'A voice model entry has no Name.' }
    if (-not $url) { throw "The voice model $name has no Url." }
    if ($expected -notmatch '^[0-9a-f]{64}$') {
        throw "The voice model $name has no valid SHA-256; check its pinned hash and run again."
    }
    $target = Join-Path $OutDir $name
    if (Test-Path -LiteralPath $target -PathType Container) {
        throw "$target is a folder, not a file. Remove or rename that folder and run fetch-voice-models.ps1 again."
    }
    if (Test-Path -LiteralPath $target -PathType Leaf) {
        $existing = Get-Sha256Hex $target
        $existingSize = (Get-Item -LiteralPath $target).Length
        $sizeOk = ($expectedSize -le 0 -or $existingSize -eq $expectedSize)
        if ($existing -eq $expected -and $sizeOk) {
            Write-Host "$name`: present, $existingSize bytes, SHA256 $existing"
            continue
        }
        Write-Host "$name`: existing file has SHA256 $existing ($existingSize bytes), expected $expected ($expectedSize bytes); downloading a fresh copy."
        Remove-FileOrThrow $target "wrong existing file"
    }

    $raw = $model.ContainsKey('Raw') -and [bool]$model.Raw
    $archive = if ($raw) { "$target.partial" } else { "$target.gz" }
    $partial = "$target.partial"
    Remove-FileOrThrow $archive "old download"
    if (-not $raw) { Remove-FileOrThrow $partial "old partial file" }

    Write-Host "Downloading $name from $url..."
    $curlArgs = @('-fsSL', '--retry', '3', '--retry-delay', '2', '-o', $archive, $url)
    & $CurlPath @curlArgs
    $code = $LASTEXITCODE
    if ($code -ne 0) {
        Remove-Item -LiteralPath $archive -Force -ErrorAction SilentlyContinue
        throw "Downloading $name failed with curl exit code $code (from $url). Check your internet connection or the URL and run fetch-voice-models.ps1 again."
    }
    if (-not (Test-Path -LiteralPath $archive -PathType Leaf)) {
        throw "Downloading $name failed: curl reported success but $archive was not created. Run fetch-voice-models.ps1 again."
    }
    if ((Get-Item -LiteralPath $archive).Length -le 0) {
        Remove-Item -LiteralPath $archive -Force -ErrorAction SilentlyContinue
        throw "Downloading $name failed: the downloaded archive $archive is empty. The empty file was removed; run fetch-voice-models.ps1 again."
    }

    if ($raw) {
        try {
            if (Test-Path -LiteralPath $target) {
                Remove-Item -LiteralPath $target -Force -ErrorAction Stop
            }
            Move-Item -LiteralPath $partial -Destination $target -Force -ErrorAction Stop
        } catch {
            Remove-Item -LiteralPath $partial -Force -ErrorAction SilentlyContinue
            throw "Saving $partial for $name failed: $($_.Exception.Message). The partial file was removed; run fetch-voice-models.ps1 again."
        }
    } else {
        try {
            $source = [IO.File]::OpenRead($archive)
            try {
                $dest = [IO.File]::Create($partial)
                try {
                    $gzip = [IO.Compression.GZipStream]::new($source, [IO.Compression.CompressionMode]::Decompress)
                    try { $gzip.CopyTo($dest) } finally { $gzip.Dispose() }
                } finally { $dest.Dispose() }
            } finally { $source.Dispose() }
            if (Test-Path -LiteralPath $target) {
                Remove-Item -LiteralPath $target -Force -ErrorAction Stop
            }
            Move-Item -LiteralPath $partial -Destination $target -Force -ErrorAction Stop
        } catch {
            Remove-Item -LiteralPath $partial -Force -ErrorAction SilentlyContinue
            Remove-Item -LiteralPath $archive -Force -ErrorAction SilentlyContinue
            throw "Unpacking $archive for $name failed: $($_.Exception.Message). The broken archive and partial file were removed; run fetch-voice-models.ps1 again."
        } finally {
            Remove-Item -LiteralPath $archive -Force -ErrorAction SilentlyContinue
        }
    }

    $size = (Get-Item -LiteralPath $target).Length
    if ($expectedSize -gt 0 -and $size -ne $expectedSize) {
        Remove-Item -LiteralPath $target -Force -ErrorAction SilentlyContinue
        throw "$name has size $size bytes, expected $expectedSize bytes. The file was removed; run fetch-voice-models.ps1 again."
    }
    $hash = Get-Sha256Hex $target
    if ($hash -ne $expected) {
        Remove-Item -LiteralPath $target -Force -ErrorAction SilentlyContinue
        throw "$name failed its SHA-256 check: got $hash ($size bytes), expected $expected. The file was removed; run fetch-voice-models.ps1 again."
    }
    Write-Host "$name`: $size bytes, SHA256 $hash"
}
if ($UsingPinned) {
    Write-Host 'Note: fr-de.tzf (French TinyASR model) is not downloaded or shipped in either release zip; pass --tinyasr-french-model PATH to jarvis-host to use your own copy. Speech models for transcribe-worker are downloaded in Settings -> Listening.'
}
