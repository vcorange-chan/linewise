# Assemble native Windows runtime inputs. Developer tools run only at build time;
# the resulting application/payload never needs Python, Cargo or CMake installed.
# Cloud release defaults to helper/tools only; local-model runtimes are explicit.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ReleaseDir,
    [string]$WhisperSourceDir,
    [string]$NativeBuildDir,
    [string]$OnnxRuntime,
    [Parameter(Mandatory = $true)][string]$FFmpeg,
    [Parameter(Mandatory = $true)][string]$FFprobe,
    [string]$VCRuntimeDirectory,
    [switch]$IncludeLocalModels,
    [string]$CMake = 'cmake',
    [string]$Cargo = 'cargo'
)
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$pin = 'd1be6fde11ac6e0407606b4e42fe72d34add8037'
function Existing-File([string]$Path, [string]$Role) {
    if (!$Path -or !(Test-Path -LiteralPath $Path -PathType Leaf)) { throw "Provide an existing $Role file." }
    return (Resolve-Path -LiteralPath $Path).ProviderPath
}
function Invoke-NativeChecked([string]$Executable, [string[]]$Arguments) {
    & $Executable @Arguments | Out-Host
    $actualExit = $LASTEXITCODE
    if ($actualExit -ne 0) { throw "$Executable failed with exit code $actualExit" }
}
function Identity([string]$Path) {
    $file = Get-Item -LiteralPath $Path
    return [ordered]@{ bytes = $file.Length; sha256 = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
}
$release = (Resolve-Path -LiteralPath $ReleaseDir).ProviderPath
if (!(Test-Path -LiteralPath $release -PathType Container)) { throw 'ReleaseDir must be an existing Flutter Release directory.' }
$ffmpegFile = Existing-File $FFmpeg 'FFmpeg executable'
$ffprobeFile = Existing-File $FFprobe 'FFprobe executable'
$nativeSources = @()
$sourceIdentity = [ordered]@{}
$ortVersion = $null
if ($IncludeLocalModels) {
    if (!$WhisperSourceDir -or !$NativeBuildDir -or !$OnnxRuntime -or !$VCRuntimeDirectory) {
        throw 'IncludeLocalModels requires WhisperSourceDir, NativeBuildDir, OnnxRuntime and VCRuntimeDirectory.'
    }
    $vendor = (Resolve-Path -LiteralPath $WhisperSourceDir).ProviderPath
    if (!(Test-Path -LiteralPath (Join-Path $vendor 'include/whisper.h') -PathType Leaf)) { throw 'Pinned whisper.cpp source is missing.' }
    $vendorHead = (& git -C $vendor rev-parse HEAD) -join ''
    if ($LASTEXITCODE -ne 0 -or $vendorHead.Trim() -ne $pin) { throw 'Whisper source differs from the fixed reviewed pin.' }
    $vendorChanges = @(& git -C $vendor status --porcelain --untracked-files=no)
    if ($LASTEXITCODE -ne 0 -or $vendorChanges.Count -ne 0) { throw 'Whisper tracked sources must match the fixed pin exactly.' }
    $ort = Existing-File $OnnxRuntime 'ONNX Runtime 1.22.0 DLL'
    $crtRoot = (Resolve-Path -LiteralPath $VCRuntimeDirectory).ProviderPath
    $crtNames = @('MSVCP140.dll', 'MSVCP140_1.dll', 'VCRUNTIME140.dll', 'VCRUNTIME140_1.dll')
    $crt = [ordered]@{}
    foreach ($name in $crtNames) { $crt[$name] = Existing-File (Join-Path $crtRoot $name) "Release CRT $name" }
    $ortVersion = [Diagnostics.FileVersionInfo]::GetVersionInfo($ort).ProductVersion
    if ($ortVersion -and $ortVersion -notmatch '^1\.22\.0(?:[.\s+-]|$)') { throw 'Use ONNX Runtime 1.22.0 to match the bundled runtime notices.' }
    $noticeRoot = Join-Path $repo 'crates/linewise-media/android/licenses'
    $whisperNotice = Existing-File (Join-Path $noticeRoot 'whisper.cpp-LICENSE.txt') 'Whisper MIT notice'
    $ortLicense = Existing-File (Join-Path $noticeRoot 'onnxruntime-1.22.0/LICENSE.txt') 'ONNX Runtime license'
    $ortNotices = Existing-File (Join-Path $noticeRoot 'onnxruntime-1.22.0/ThirdPartyNotices.txt') 'ONNX Runtime third-party notices'
    $nativeSources = @('crates/linewise-media/native-whisper/CMakeLists.txt',
        'crates/linewise-media/native-whisper/worker.cpp',
        'crates/linewise-media/native-whisper/shared_engine.hpp',
        'crates/linewise-media/android/src/main/cpp/native_session.hpp',
        'crates/linewise-media/android/src/main/cpp/native_response.hpp')
    $sourceIdentity = [ordered]@{}
    foreach ($relative in $nativeSources) { $sourceIdentity[$relative] = Identity (Join-Path $repo $relative) }
    $build = [IO.Path]::GetFullPath($NativeBuildDir)
}
Push-Location $repo
try {
    if ($IncludeLocalModels) {
        Invoke-NativeChecked $CMake @('-S', (Join-Path $repo 'crates/linewise-media/native-whisper'), '-B', $build,
            '-G', 'Visual Studio 17 2022', '-A', 'x64', "-DWHISPER_SOURCE_DIR=$vendor", '-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded')
        Invoke-NativeChecked $CMake @('--build', $build, '--config', 'Release', '--target', 'linewise-whisper-worker', '--', '/m:1')
    }
    $oldFlags = $env:RUSTFLAGS
    $oldEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS
    try {
        $env:RUSTFLAGS = ($oldFlags + ' -Ctarget-feature=+crt-static').Trim()
        $env:CARGO_ENCODED_RUSTFLAGS = if ($oldEncodedFlags) { $oldEncodedFlags + [char]31 + '-Ctarget-feature=+crt-static' } else { $null }
        Invoke-NativeChecked $Cargo @('build', '-p', 'linewise-bootstrap', '--bin', 'omp-setup', '--features', 'factory-media',
            '--release', '--target', 'x86_64-pc-windows-msvc', '--target-dir', (Join-Path $repo 'target'), '--offline', '--locked', '-j', '1')
    } finally {
        $env:RUSTFLAGS = $oldFlags
        $env:CARGO_ENCODED_RUSTFLAGS = $oldEncodedFlags
    }
} finally { Pop-Location }
if ($IncludeLocalModels) { $worker = Existing-File (Join-Path $build 'Release/linewise-whisper-worker.exe') 'native Whisper worker' }
$helper = Existing-File (Join-Path $repo 'target/x86_64-pc-windows-msvc/release/omp-setup.exe') 'setup helper'
$copies = [ordered]@{
    'omp-setup.exe' = $helper
    'tools/ffmpeg.exe' = $ffmpegFile
    'tools/ffprobe.exe' = $ffprobeFile
}
if ($IncludeLocalModels) {
    $copies['linewise-whisper-worker.exe'] = $worker
    $copies['onnxruntime.dll'] = $ort
    $copies['notices/linewise-media/whisper.cpp-LICENSE.txt'] = $whisperNotice
    $copies['notices/onnxruntime-1.22.0/LICENSE.txt'] = $ortLicense
    $copies['notices/onnxruntime-1.22.0/ThirdPartyNotices.txt'] = $ortNotices
    foreach ($name in $crtNames) { $copies[$name] = $crt[$name] }
    $providers = Join-Path ([IO.Path]::GetDirectoryName($ort)) 'onnxruntime_providers_shared.dll'
    if (Test-Path -LiteralPath $providers -PathType Leaf) { $copies['onnxruntime_providers_shared.dll'] = $providers }
}
$files = [ordered]@{}
foreach ($relative in $copies.Keys) {
    $source = $copies[$relative]
    $before = Identity $source
    $destination = Join-Path $release $relative
    New-Item -ItemType Directory -Path ([IO.Path]::GetDirectoryName($destination)) -Force | Out-Null
    if (![string]::Equals([IO.Path]::GetFullPath($source), [IO.Path]::GetFullPath($destination), [StringComparison]::OrdinalIgnoreCase)) {
        Copy-Item -LiteralPath $source -Destination $destination -Force
    }
    $copied = Identity $destination
    if (($before | ConvertTo-Json -Compress) -ne ($copied | ConvertTo-Json -Compress) -or
        ($before | ConvertTo-Json -Compress) -ne ((Identity $source) | ConvertTo-Json -Compress)) { throw 'Native runtime input changed while copying.' }
    $files[$relative] = $copied
}
foreach ($relative in $nativeSources) {
    if (($sourceIdentity[$relative] | ConvertTo-Json -Compress) -ne ((Identity (Join-Path $repo $relative)) | ConvertTo-Json -Compress)) {
        throw 'Native worker sources changed during preparation.'
    }
}
$result = [ordered]@{
    schema_version = 1
    local_models_prepared = [bool]$IncludeLocalModels
    whisper_commit = if ($IncludeLocalModels) { $pin } else { $null }
    whisper_device = if ($IncludeLocalModels) { 'cpu' } else { $null }
    whisper_msvc_runtime = if ($IncludeLocalModels) { 'MultiThreaded' } else { $null }
    setup_rust_target = 'x86_64-pc-windows-msvc'
    setup_crt_static = $true
    onnxruntime_product_version = $ortVersion
    sources = $sourceIdentity
    files = $files
    ffmpeg_source_correspondence_confirmed = $false
    ffmpeg_source_note = 'Explicit existing build input; binary hashes are recorded. Producer recipe, static dependencies and corresponding-source completeness have not been verified.'
    legal_or_distribution_approval = $false
    pe_import_validation = 'Required after assembly by verify-windows-contents; preparation is not a PE acceptance receipt.'
    runtime_python_required = $false
}
$json = $result | ConvertTo-Json -Depth 8
[IO.File]::WriteAllText((Join-Path $release 'native-runtime.json'), $json, [Text.UTF8Encoding]::new($false))
$json
