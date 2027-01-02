# Portable checks for packaging/fetch-voice-models.ps1. Uses small local gzip
# and raw fixtures and file:// URLs, so it needs curl but no network access.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression
$script = Join-Path $PSScriptRoot 'fetch-voice-models.ps1'
$root = Join-Path ([IO.Path]::GetTempPath()) ("jarvis-fetch-test-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force -Path $root | Out-Null
$passed = 0

function Get-Sha256Hex([string]$Path) {
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function New-Fixture([string]$Folder, [string]$Name, [byte[]]$Payload) {
    New-Item -ItemType Directory -Force -Path $Folder | Out-Null
    $plain = Join-Path $Folder "$Name.plain"
    [IO.File]::WriteAllBytes($plain, $Payload)
    $gz = "$plain.gz"
    $input = [IO.File]::OpenRead($plain)
    try {
        $output = [IO.File]::Create($gz)
        try {
            $gzip = [IO.Compression.GZipStream]::new($output, [IO.Compression.CompressionMode]::Compress)
            try { $input.CopyTo($gzip) } finally { $gzip.Dispose() }
        } finally { $output.Dispose() }
    } finally { $input.Dispose() }
    return @{
        Path = $gz
        Url = ([Uri]::new([IO.Path]::GetFullPath($gz))).AbsoluteUri
        Sha256 = Get-Sha256Hex $plain
        Size = [long]$Payload.Length
    }
}

function Invoke-Fetch([string]$OutDir, [object[]]$Models) {
    return (& $script -OutDir $OutDir -Models $Models *>&1 | Out-String)
}

function Assert-Contains([string]$Text, [string]$Needle, [string]$Label) {
    if ($Text -notlike "*$Needle*") {
        throw "$Label failed: expected to find '$Needle' in output:`n$Text"
    }
}

function Assert-Throws([scriptblock]$Block, [string]$Needle, [string]$Label) {
    try {
        & $Block
    } catch {
        $message = $_.Exception.Message
        if ($message -notlike "*$Needle*") {
            throw "$Label failed: expected error containing '$Needle', got: $message"
        }
        return
    }
    throw "$Label failed: expected an error containing '$Needle' but nothing was thrown"
}

try {
    $fixtures = Join-Path $root 'fixtures'
    $good = New-Fixture $fixtures 'good-model.bin' ([Text.Encoding]::UTF8.GetBytes("good voice model fixture`n"))
    $goodModel = @{ Name = 'good.bin'; Url = $good.Url; Sha256 = $good.Sha256; Size = $good.Size }

    # 1. Fresh download unpacks, verifies and reports the result.
    $out1 = Join-Path $root 'fresh out'
    $log = Invoke-Fetch $out1 @($goodModel)
    $target = Join-Path $out1 'good.bin'
    Assert-Contains $log 'Downloading good.bin from' 'fresh download log'
    Assert-Contains $log 'good.bin: ' 'fresh download summary'
    if (-not (Test-Path -LiteralPath $target)) { throw 'fresh download did not create the model file' }
    if ((Get-Sha256Hex $target) -ne $good.Sha256) { throw 'fresh download content does not match' }
    $leftovers = @(Get-ChildItem -LiteralPath $out1 -Force | Where-Object { $_.Name -like '*.gz' -or $_.Name -like '*.partial' })
    if ($leftovers.Count -gt 0) { throw "fresh download left temporary files: $($leftovers.Name -join ', ')" }
    $passed++

    # 2. A second run keeps a verified file without downloading again.
    $log = Invoke-Fetch $out1 @($goodModel)
    Assert-Contains $log 'good.bin: present,' 'second run skips verified file'
    if ($log -like '*Downloading good.bin*') { throw 'second run downloaded a verified file again' }
    $passed++

    # 3. A wrong existing file is replaced with a fresh download.
    [IO.File]::WriteAllText($target, 'wrong bytes')
    $log = Invoke-Fetch $out1 @($goodModel)
    Assert-Contains $log 'downloading a fresh copy' 'wrong existing file is replaced'
    if ((Get-Sha256Hex $target) -ne $good.Sha256) { throw 'wrong existing file was not repaired' }
    $passed++

    # 4. A hash mismatch removes the unpacked file and any temporary files.
    $out4 = Join-Path $root 'bad hash'
    $badHash = @{ Name = 'bad.bin'; Url = $good.Url; Sha256 = ('0' * 64); Size = $good.Size }
    Assert-Throws { Invoke-Fetch $out4 @($badHash) } 'failed its SHA-256 check' 'bad hash'
    if (Test-Path -LiteralPath (Join-Path $out4 'bad.bin')) { throw 'bad hash left the model file behind' }
    $left = @(Get-ChildItem -LiteralPath $out4 -Force)
    if ($left.Count -gt 0) { throw "bad hash left files behind: $($left.Name -join ', ')" }
    $passed++

    # 5. A size mismatch is reported clearly and the file is removed.
    $out5 = Join-Path $root 'bad size'
    $badSize = @{ Name = 'size.bin'; Url = $good.Url; Sha256 = $good.Sha256; Size = ($good.Size + 10) }
    Assert-Throws { Invoke-Fetch $out5 @($badSize) } 'has size' 'bad size'
    if (Test-Path -LiteralPath (Join-Path $out5 'size.bin')) { throw 'bad size left the model file behind' }
    $passed++

    # 6. A corrupt gzip archive reports unpacking and leaves nothing behind.
    $corrupt = Join-Path $root 'corrupt'
    New-Item -ItemType Directory -Force -Path $corrupt | Out-Null
    $badGz = Join-Path $corrupt 'broken.bin.gz'
    [IO.File]::WriteAllText($badGz, 'not a gzip file')
    $out6 = Join-Path $root 'bad gzip'
    $badGzip = @{ Name = 'broken.bin'; Url = ([Uri]::new([IO.Path]::GetFullPath($badGz))).AbsoluteUri; Sha256 = ('a' * 64); Size = 5 }
    Assert-Throws { Invoke-Fetch $out6 @($badGzip) } 'Unpacking' 'bad gzip'
    $left = @(Get-ChildItem -LiteralPath $out6 -Force)
    if ($left.Count -gt 0) { throw "bad gzip left files behind: $($left.Name -join ', ')" }
    $passed++

    # 7. A failed curl download gives the exit code and cleans up.
    $out7 = Join-Path $root 'missing url'
    $missing = @{ Name = 'missing.bin'; Url = ([Uri]::new([IO.Path]::GetFullPath((Join-Path $root 'no-such-file.gz')))).AbsoluteUri; Sha256 = ('a' * 64); Size = 5 }
    Assert-Throws { Invoke-Fetch $out7 @($missing) } 'failed with curl exit code' 'missing url'
    $left = @(Get-ChildItem -LiteralPath $out7 -Force)
    if ($left.Count -gt 0) { throw "missing url left files behind: $($left.Name -join ', ')" }
    $passed++

    # 8. An output path that is a file fails with a clear reason.
    $fileOut = Join-Path $root 'not a folder'
    [IO.File]::WriteAllText($fileOut, 'x')
    Assert-Throws { Invoke-Fetch $fileOut @($goodModel) } 'is a file, not a folder' 'output file'
    $passed++

    # 9. A folder in the way of the model file fails with a clear reason.
    $out9 = Join-Path $root 'folder in the way'
    New-Item -ItemType Directory -Force -Path (Join-Path $out9 'good.bin') | Out-Null
    Assert-Throws { Invoke-Fetch $out9 @($goodModel) } 'is a folder, not a file' 'folder in the way'
    $passed++

    # 10. A raw (not gzip) download is saved and verified.
    $rawSrc = Join-Path $root 'raw-source'
    New-Item -ItemType Directory -Force -Path $rawSrc | Out-Null
    $rawPath = Join-Path $rawSrc 'silero-fixture.gguf'
    [IO.File]::WriteAllText($rawPath, 'raw gguf fixture')
    $rawModel = @{
        Name = 'silero-fixture.gguf'
        Url = ([Uri]::new([IO.Path]::GetFullPath($rawPath))).AbsoluteUri
        Sha256 = Get-Sha256Hex $rawPath
        Size = (Get-Item -LiteralPath $rawPath).Length
        Raw = $true
    }
    $out10 = Join-Path $root 'raw out'
    $log = Invoke-Fetch $out10 @($rawModel)
    $target10 = Join-Path $out10 'silero-fixture.gguf'
    Assert-Contains $log 'silero-fixture.gguf: ' 'raw download summary'
    if (-not (Test-Path -LiteralPath $target10)) { throw 'raw download did not create the model file' }
    if ((Get-Sha256Hex $target10) -ne $rawModel.Sha256) { throw 'raw download content does not match' }
    $leftovers = @(Get-ChildItem -LiteralPath $out10 -Force | Where-Object { $_.Name -like '*.gz' -or $_.Name -like '*.partial' })
    if ($leftovers.Count -gt 0) { throw "raw download left temporary files: $($leftovers.Name -join ', ')" }
    $passed++

    Write-Host "fetch-voice-models.ps1 tests passed: $passed"
} finally {
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
