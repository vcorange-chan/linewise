# Assemble native Windows runtime inputs. Developer tools run only at build time;
# the resulting application/payload never needs Python, Cargo or CMake installed.
# Cloud release defaults to helper/tools only; local-model runtimes are explicit.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ReleaseDir,
    [string]$WhisperSourceDir,
    [string]$NativeBuildDir,
    [string]$PreparedWhisperWorker,
    [string]$ExpectedWorkerSha256,
    [string]$OnnxRuntime,
    [string]$CudaToolkitRoot,
    [string]$CudaArchitectures = '89',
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
function Resolve-PreparedWhisperWorker([string]$Path, [string]$ExpectedSha256, [bool]$LocalModels) {
    if ([bool]$Path -ne [bool]$ExpectedSha256) { throw 'PreparedWhisperWorker and ExpectedWorkerSha256 must be provided together.' }
    if (!$Path) { return $null }
    if (!$LocalModels) { throw 'PreparedWhisperWorker requires IncludeLocalModels.' }
    if ($ExpectedSha256 -notmatch '^[a-fA-F0-9]{64}$') { throw 'ExpectedWorkerSha256 must be a SHA256 hex digest.' }
    if (!(Test-Path -LiteralPath $Path -PathType Leaf)) { throw 'PreparedWhisperWorker must be an existing file.' }
    $resolved = (Resolve-Path -LiteralPath $Path).ProviderPath
    if ((Get-FileHash -LiteralPath $resolved -Algorithm SHA256).Hash.ToLowerInvariant() -ne $ExpectedSha256.ToLowerInvariant()) {
        throw 'PreparedWhisperWorker differs from ExpectedWorkerSha256.'
    }
    return $resolved
}
$preparedWorker = Resolve-PreparedWhisperWorker $PreparedWhisperWorker $ExpectedWorkerSha256 ([bool]$IncludeLocalModels)
if ($preparedWorker) { $ExpectedWorkerSha256 = $ExpectedWorkerSha256.ToLowerInvariant() }
$release = (Resolve-Path -LiteralPath $ReleaseDir).ProviderPath
if (!(Test-Path -LiteralPath $release -PathType Container)) { throw 'ReleaseDir must be an existing Flutter Release directory.' }
$ffmpegFile = Existing-File $FFmpeg 'FFmpeg executable'
$ffprobeFile = Existing-File $FFprobe 'FFprobe executable'
$nativeSources = @()
$sourceIdentity = [ordered]@{}
$ortVersion = $null
$ortIdentity = $null
$cudaIdentity = $null
$cudaCopies = [ordered]@{}
if ($IncludeLocalModels) {
    if (!$WhisperSourceDir -or (!$preparedWorker -and !$NativeBuildDir) -or !$OnnxRuntime -or !$VCRuntimeDirectory) {
        throw 'IncludeLocalModels requires WhisperSourceDir, OnnxRuntime, VCRuntimeDirectory and either NativeBuildDir or a verified PreparedWhisperWorker.'
    }
    $vendor = (Resolve-Path -LiteralPath $WhisperSourceDir).ProviderPath
    if (!(Test-Path -LiteralPath (Join-Path $vendor 'include/whisper.h') -PathType Leaf)) { throw 'Pinned whisper.cpp source is missing.' }
    $vendorHead = (& git -C $vendor rev-parse HEAD) -join ''
    if ($LASTEXITCODE -ne 0 -or $vendorHead.Trim() -ne $pin) { throw 'Whisper source differs from the fixed reviewed pin.' }
    $vendorChanges = @(& git -C $vendor status --porcelain --untracked-files=no)
    if ($LASTEXITCODE -ne 0 -or $vendorChanges.Count -ne 0) { throw 'Whisper tracked sources must match the fixed pin exactly.' }
    # CUDA is a developer/build dependency only. The two cuBLAS DLLs and
    # their license travel with the candidate; users need only a GPU driver.
    if (!$CudaToolkitRoot) {
        $nvccCommand = Get-Command nvcc -ErrorAction SilentlyContinue
        if (!$nvccCommand) { throw 'Provide CudaToolkitRoot for the CUDA-only Whisper worker.' }
        $CudaToolkitRoot = Split-Path (Split-Path $nvccCommand.Source -Parent) -Parent
    }
    # CMake compares its generator toolset string literally when reusing a cache.
    # Keep the same slash form as the reviewed CUDA build directory.
    $cudaRoot = (Resolve-Path -LiteralPath $CudaToolkitRoot).ProviderPath.Replace('\', '/')
    $nvcc = Existing-File (Join-Path $cudaRoot 'bin/nvcc.exe') 'CUDA compiler'
    $cudaVersionOutput = (& $nvcc '--version') -join "`n"
    if ($LASTEXITCODE -ne 0) { throw 'Could not identify the installed CUDA compiler.' }
    $cudaVersion = [regex]::Match($cudaVersionOutput, 'release\s+(\d+)\.(\d+)')
    if (!$cudaVersion.Success) { throw 'CUDA compiler did not identify its release.' }
    $cudaMajor = $cudaVersion.Groups[1].Value
    $cudaBin = Join-Path $cudaRoot 'bin/x64'
    if (!(Test-Path -LiteralPath $cudaBin -PathType Container)) { $cudaBin = Join-Path $cudaRoot 'bin' }
    foreach ($name in @("cublas64_$cudaMajor.dll", "cublasLt64_$cudaMajor.dll")) {
        $cudaCopies[$name] = Existing-File (Join-Path $cudaBin $name) "CUDA runtime $name"
    }
    $cudaCopies['notices/cuda/EULA.txt'] = Existing-File (Join-Path $cudaRoot 'EULA.txt') 'CUDA redistribution license'
    $cudaIdentity = [ordered]@{
        backend_policy = 'cuda-required-v1'
        toolkit_release = $cudaVersion.Value
        compiler = Identity $nvcc
        architectures = $CudaArchitectures
        cudart_linkage = 'static'
        cublas_linkage = 'packaged dynamic libraries; verify final PE imports'
        driver_bundled = $false
        model_inference_verified = $false
    }
    $ort = Existing-File $OnnxRuntime 'ONNX Runtime 1.22.0 DLL'
    $crtRoot = (Resolve-Path -LiteralPath $VCRuntimeDirectory).ProviderPath
    $crtNames = @('MSVCP140.dll', 'MSVCP140_1.dll', 'VCRUNTIME140.dll', 'VCRUNTIME140_1.dll')
    $crt = [ordered]@{}
    foreach ($name in $crtNames) { $crt[$name] = Existing-File (Join-Path $crtRoot $name) "Release CRT $name" }
    $ortIdentity = & (Join-Path $PSScriptRoot 'resolve-windows-onnx-runtime.ps1') -OnnxRuntime $ort
    $ortVersion = $ortIdentity.windows_product_version
    $noticeRoot = Join-Path $repo 'crates/linewise-media/android/licenses'
    $whisperNotice = Existing-File (Join-Path $noticeRoot 'whisper.cpp-LICENSE.txt') 'Whisper MIT notice'
    $ortLicense = Existing-File (Join-Path $noticeRoot 'onnxruntime-1.22.0/LICENSE.txt') 'ONNX Runtime license'
    $ortNotices = Existing-File (Join-Path $noticeRoot 'onnxruntime-1.22.0/ThirdPartyNotices.txt') 'ONNX Runtime third-party notices'
    $nativeSources = @('crates/linewise-media/native-whisper/CMakeLists.txt',
        'crates/linewise-media/native-whisper/worker.cpp',
        'crates/linewise-media/native-whisper/shared_engine.hpp',
        'crates/linewise-media/native-whisper/gpu_backend.hpp',
        'crates/linewise-media/android/src/main/cpp/native_session.hpp',
        'crates/linewise-media/android/src/main/cpp/native_response.hpp')
    $sourceIdentity = [ordered]@{}
    foreach ($relative in $nativeSources) { $sourceIdentity[$relative] = Identity (Join-Path $repo $relative) }
    $build = if ($preparedWorker) { $null } else { [IO.Path]::GetFullPath($NativeBuildDir) }
}
Push-Location $repo
try {
    if ($IncludeLocalModels -and !$preparedWorker) {
        Invoke-NativeChecked $CMake @('-S', (Join-Path $repo 'crates/linewise-media/native-whisper'), '-B', $build,
            '-G', 'Visual Studio 17 2022', '-A', 'x64', '-T', "cuda=$cudaRoot", "-DWHISPER_SOURCE_DIR=$vendor",
            "-DCUDAToolkit_ROOT=$cudaRoot", "-DLINEWISE_CUDA_ARCHITECTURES=$CudaArchitectures", '-DCMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded')
        Invoke-NativeChecked $CMake @('--build', $build, '--config', 'Release', '--target', 'linewise-whisper-worker', '--', '/m:1')
    }
    $oldFlags = $env:RUSTFLAGS
    $oldEncodedFlags = $env:CARGO_ENCODED_RUSTFLAGS
    try {
        $env:RUSTFLAGS = ($oldFlags + ' -Ctarget-feature=+crt-static').Trim()
        $env:CARGO_ENCODED_RUSTFLAGS = if ($oldEncodedFlags) { $oldEncodedFlags + [char]31 + '-Ctarget-feature=+crt-static' } else { $null }
        Invoke-NativeChecked $Cargo @('build', '-p', 'linewise-bootstrap', '--bin', 'omp-setup', '--features', 'factory-native-ctc',
            '--release', '--target', 'x86_64-pc-windows-msvc', '--target-dir', (Join-Path $repo 'target'), '--offline', '--locked', '-j', '1')
    } finally {
        $env:RUSTFLAGS = $oldFlags
        $env:CARGO_ENCODED_RUSTFLAGS = $oldEncodedFlags
    }
} finally { Pop-Location }
if ($IncludeLocalModels) {
    $worker = if ($preparedWorker) { Existing-File $preparedWorker 'prepared Whisper worker' }
        else { Existing-File (Join-Path $build 'Release/linewise-whisper-worker.exe') 'native Whisper worker' }
    if ($preparedWorker -and (Identity $worker).sha256 -ne $ExpectedWorkerSha256) { throw 'Prepared Whisper worker changed before assembly.' }
}
$helper = Existing-File (Join-Path $repo 'target/x86_64-pc-windows-msvc/release/omp-setup.exe') 'setup helper'
$copies = [ordered]@{
    'omp-setup.exe' = $helper
    'tools/ffmpeg.exe' = $ffmpegFile
    'tools/ffprobe.exe' = $ffprobeFile
}
if ($IncludeLocalModels) {
    $copies['linewise-whisper-worker.exe'] = $worker
    foreach ($name in $cudaCopies.Keys) { $copies[$name] = $cudaCopies[$name] }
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
if ($preparedWorker -and ($files['linewise-whisper-worker.exe'].sha256 -ne $ExpectedWorkerSha256 -or
    (Identity $preparedWorker).sha256 -ne $ExpectedWorkerSha256)) { throw 'Prepared Whisper worker changed during assembly.' }
foreach ($relative in $nativeSources) {
    if (($sourceIdentity[$relative] | ConvertTo-Json -Compress) -ne ((Identity (Join-Path $repo $relative)) | ConvertTo-Json -Compress)) {
        throw 'Native worker sources changed during preparation.'
    }
}
$result = [ordered]@{
    schema_version = 1
    local_models_prepared = [bool]$IncludeLocalModels
    whisper_worker_preparation = if ($IncludeLocalModels) { [ordered]@{
        strategy = if ($preparedWorker) { 'verified-existing-worker' } else { 'cmake-build' }
        input_path = $worker
        expected_sha256 = if ($preparedWorker) { $ExpectedWorkerSha256 } else { $null }
        identity = Identity $worker
        cmake_executed = !$preparedWorker
    } } else { $null }
    whisper_commit = if ($IncludeLocalModels) { $pin } else { $null }
    whisper_device = if ($IncludeLocalModels) { 'cuda-required' } else { $null }
    whisper_cuda = $cudaIdentity
    whisper_msvc_runtime = if ($IncludeLocalModels) { 'MultiThreaded' } else { $null }
    setup_rust_target = 'x86_64-pc-windows-msvc'
    setup_crt_static = $true
    onnxruntime_product_version = $ortVersion
    onnxruntime_distribution = $ortIdentity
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
