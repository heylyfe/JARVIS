# Downloads the pinned TinyASR English model and Silero VAD and checks their
# SHA-256 before the release workflow stages them in the Windows zip.
param(
    [Parameter(Mandatory = $true)]
    [string]$OutDir
)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression

$Models = @(
    @{
        Name = 'en-ru-uk.tzf'
        Url = 'https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-ru-uk.tzf.gz'
        Sha256 = '78ab8bfdf294829dcc804ec9403283bb9ce4e69483ea59812c49ea5934b7ee69'
    },
    @{
        Name = 'silero_vad.onnx'
        Url = 'https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/silero_vad.onnx.gz'
        Sha256 = 'f6f4407b41e05e277e7f5cfd9b9ae957b1dfe763c6076a934734c0b448e09b31'
    }
)

New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
foreach ($model in $Models) {
    $target = Join-Path $OutDir $model.Name
    if (Test-Path -LiteralPath $target -PathType Leaf) {
        $existing = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
        if ($existing -eq $model.Sha256) {
            Write-Host "$($model.Name): present, SHA256 $existing"
            continue
        }
        Remove-Item -LiteralPath $target -Force
    }
    $archive = "$target.gz"
    Write-Host "Downloading $($model.Name) from Hugging Face..."
    & curl.exe -fsSL --retry 3 --retry-delay 2 -o $archive $model.Url
    if ($LASTEXITCODE -ne 0) {
        throw "Downloading $($model.Name) failed with exit code $LASTEXITCODE"
    }
    try {
        $source = [IO.File]::OpenRead($archive)
        try {
            $dest = [IO.File]::Create($target)
            try {
                $gzip = [IO.Compression.GZipStream]::new($source, [IO.Compression.CompressionMode]::Decompress)
                try { $gzip.CopyTo($dest) } finally { $gzip.Dispose() }
            } finally { $dest.Dispose() }
        } finally { $source.Dispose() }
    } finally {
        Remove-Item -LiteralPath $archive -Force -ErrorAction SilentlyContinue
    }
    $hash = (Get-FileHash -LiteralPath $target -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($hash -ne $model.Sha256) {
        Remove-Item -LiteralPath $target -Force -ErrorAction SilentlyContinue
        throw "$($model.Name) SHA256 is $hash, expected $($model.Sha256)"
    }
    $size = (Get-Item -LiteralPath $target).Length
    Write-Host "$($model.Name): $size bytes, SHA256 $hash"
}
