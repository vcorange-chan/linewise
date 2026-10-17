param(
    [Parameter(Mandatory = $true)][string]$ApkPath,
    [string[]]$RequiredAbis = @('arm64-v8a'),
    [switch]$RequireWhisper
)

$ErrorActionPreference = 'Stop'
$apk = (Resolve-Path -LiteralPath $ApkPath).Path
$machines = @{ 'arm64-v8a' = 183; 'x86_64' = 62 }
$archive = [System.IO.Compression.ZipFile]::OpenRead($apk)
try {
    if ($null -eq $archive.GetEntry('AndroidManifest.xml')) {
        throw 'APK has no AndroidManifest.xml.'
    }
    foreach ($nativeEntry in $archive.Entries) {
        if ($nativeEntry.FullName -match '^lib/([^/]+)/[^/]+\.so$') {
            $engineName = "lib/$($Matches[1])/libflutter.so"
            if ($null -eq $archive.GetEntry($engineName)) {
                throw "APK advertises a native ABI with no matching Flutter engine: $($nativeEntry.FullName) -> $engineName"
            }
            if ($null -eq $archive.GetEntry("lib/$($Matches[1])/liblinewise_ffi.so")) {
                throw "APK has a native ABI with no matching Rust bridge: $($Matches[1])"
            }
        }
    }
    foreach ($abi in $RequiredAbis) {
        if (-not $machines.ContainsKey($abi)) { throw "Unsupported verification ABI: $abi" }
        $name = "lib/$abi/liblinewise_ffi.so"
        $entry = $archive.GetEntry($name)
        if ($null -eq $entry) { throw "Rust bridge missing from APK: $name" }
        if ($RequireWhisper -and $null -eq $archive.GetEntry("lib/$abi/liblinewise_whisper.so")) {
            throw "Local Whisper JNI missing from APK: $abi"
        }
        $inputStream = $entry.Open()
        $buffer = [System.IO.MemoryStream]::new()
        try {
            $inputStream.CopyTo($buffer)
            $bytes = $buffer.ToArray()
        } finally {
            $inputStream.Dispose()
            $buffer.Dispose()
        }
        if ($bytes.Length -lt 64 -or $bytes[0] -ne 127 -or
            $bytes[1] -ne 69 -or $bytes[2] -ne 76 -or $bytes[3] -ne 70 -or
            $bytes[4] -ne 2 -or $bytes[5] -ne 1 -or
            [BitConverter]::ToUInt16($bytes, 18) -ne $machines[$abi]) {
            throw "Rust bridge is not the expected 64-bit little-endian ELF: $name"
        }
        $tableOffset = [BitConverter]::ToUInt64($bytes, 32)
        $entrySize = [BitConverter]::ToUInt16($bytes, 54)
        $entryCount = [BitConverter]::ToUInt16($bytes, 56)
        if ($entrySize -lt 56 -or $entryCount -eq 0 -or
            $tableOffset + $entrySize * $entryCount -gt $bytes.Length) {
            throw "Invalid ELF program header table: $name"
        }
        $loads = 0
        for ($index = 0; $index -lt $entryCount; $index++) {
            $offset = [int]($tableOffset + $entrySize * $index)
            if ([BitConverter]::ToUInt32($bytes, $offset) -ne 1) { continue }
            $loads++
            $alignment = [BitConverter]::ToUInt64($bytes, $offset + 48)
            if ($alignment -lt 16384) {
                throw "ELF LOAD alignment is below 16 KiB: $name ($alignment bytes)"
            }
        }
        if ($loads -eq 0) { throw "ELF has no LOAD segments: $name" }
        Write-Output "${name}: $($bytes.Length) bytes, ELF architecture and 16 KiB LOAD alignment verified."
    }
} finally {
    $archive.Dispose()
}
Write-Output "APK SHA-256: $((Get-FileHash -LiteralPath $apk -Algorithm SHA256).Hash.ToLowerInvariant())"
