param(
    [Parameter(Mandatory = $true)][string]$ApkPath,
    [string[]]$RequiredAbis = @('arm64-v8a'),
    [switch]$RequireWhisper
)

$ErrorActionPreference = 'Stop'
$apk = (Resolve-Path -LiteralPath $ApkPath).Path
Add-Type -AssemblyName System.IO.Compression.FileSystem
$machines = @{ 'arm64-v8a' = 183; 'x86_64' = 62 }
function Read-EntryBytes([System.IO.Compression.ZipArchive]$Archive, [string]$Name) {
    $entry = $Archive.GetEntry($Name)
    if ($null -eq $entry) { throw "Native library missing from APK: $Name" }
    $inputStream = $entry.Open()
    $buffer = [System.IO.MemoryStream]::new()
    try {
        $inputStream.CopyTo($buffer)
        return $buffer.ToArray()
    } finally {
        $inputStream.Dispose()
        $buffer.Dispose()
    }
}
function Test-Elf64([byte[]]$Bytes, [string]$Name, [int]$Machine) {
    if ($Bytes.Length -lt 64 -or $Bytes[0] -ne 127 -or
        $Bytes[1] -ne 69 -or $Bytes[2] -ne 76 -or $Bytes[3] -ne 70 -or
        $Bytes[4] -ne 2 -or $Bytes[5] -ne 1 -or
        [BitConverter]::ToUInt16($Bytes, 18) -ne $Machine) {
        throw "Native library is not the expected 64-bit little-endian ELF: $Name"
    }
    $tableOffset = [BitConverter]::ToUInt64($Bytes, 32)
    $entrySize = [BitConverter]::ToUInt16($Bytes, 54)
    $entryCount = [BitConverter]::ToUInt16($Bytes, 56)
    if ($entrySize -lt 56 -or $entryCount -eq 0 -or
        $tableOffset + $entrySize * $entryCount -gt $Bytes.Length) {
        throw "Invalid ELF program header table: $Name"
    }
    $loads = 0
    for ($index = 0; $index -lt $entryCount; $index++) {
        $offset = [int]($tableOffset + $entrySize * $index)
        if ([BitConverter]::ToUInt32($Bytes, $offset) -ne 1) { continue }
        $loads++
        $alignment = [BitConverter]::ToUInt64($Bytes, $offset + 48)
        if ($alignment -lt 16384) {
            throw "ELF LOAD alignment is below 16 KiB: $Name ($alignment bytes)"
        }
    }
    if ($loads -eq 0) { throw "ELF has no LOAD segments: $Name" }
    Write-Output "${Name}: $($Bytes.Length) bytes, ELF architecture and 16 KiB LOAD alignment verified."
}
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
        Test-Elf64 (Read-EntryBytes $archive $name) $name $machines[$abi]
        if ($RequireWhisper) {
            $whisperName = "lib/$abi/liblinewise_whisper.so"
            if ($null -eq $archive.GetEntry($whisperName)) {
                throw "Local Whisper JNI missing from APK: $whisperName"
            }
            Test-Elf64 (Read-EntryBytes $archive $whisperName) $whisperName $machines[$abi]
        }
    }
} finally {
    $archive.Dispose()
}
$hashStream = [IO.File]::OpenRead($apk)
$sha256 = [Security.Cryptography.SHA256]::Create()
try {
    $digest = ([BitConverter]::ToString($sha256.ComputeHash($hashStream))).Replace('-', '').ToLowerInvariant()
    Write-Output "APK SHA-256: $digest"
} finally {
    $sha256.Dispose()
    $hashStream.Dispose()
}
