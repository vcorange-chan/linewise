param(
    [ValidateSet('Windows', 'Android', 'Both')][string]$Target = 'Both',
    [string]$OutputDirectory,
    [string]$Flutter = 'flutter',
    [string]$Python = 'python',
    [string]$AndroidSdk = $env:ANDROID_HOME,
    [string]$JavaHome = $env:JAVA_HOME,
    [string]$ExpectedAndroidCertificateSha256,
    [switch]$IncludeLocalModels,
    [string]$WhisperSourceDir,
    [string]$NativeBuildDir,
    [string]$PreparedWhisperWorker,
    [string]$ExpectedWorkerSha256,
    [string]$OnnxRuntime,
    [string]$CudaToolkitRoot,
    [string]$CudaArchitectures = '89',
    [string]$FFmpeg,
    [string]$FFprobe,
    [string]$VCRuntimeDirectory,
    [string]$InnoCompiler,
    [string]$CMake = 'cmake',
    # Resolve Pub/Cargo only from existing caches. Native vendor archives must
    # already be staged in the build directory for their CMake integration.
    [switch]$Offline,
    [switch]$SkipChecks
)
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$app = Join-Path $repo 'apps/linewise_app'
$output = if ($OutputDirectory) { [IO.Path]::GetFullPath($OutputDirectory) } else { Join-Path $repo 'target/geek-release' }
$mediaSupport = Join-Path $repo 'crates/linewise-media/android/release_support.py'
$releaseSupport = Join-Path $repo 'scripts/release_support.py'
$runtimeNoticeSupport = Join-Path $repo 'scripts/media_notice_bundle.py'
function Invoke-Checked([string]$Executable, [string[]]$Arguments) {
    & $Executable @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Executable failed with exit code $LASTEXITCODE" }
}
function Read-Proof([string]$Script, [string[]]$Arguments) {
    $proof = & $Python $Script @Arguments
    if ($LASTEXITCODE -ne 0) { throw ("Release check failed with exit code $LASTEXITCODE : " + ($proof -join "`n")) }
    return (($proof -join "`n") | ConvertFrom-Json)
}
function Read-MediaProof([string[]]$Arguments) { Read-Proof $mediaSupport $Arguments }
function Read-ReleaseProof([string[]]$Arguments) { Read-Proof $releaseSupport $Arguments }
function Read-RuntimeNoticeProof([string[]]$Arguments) { Read-Proof $runtimeNoticeSupport $Arguments }
function Get-ReleaseDigest([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    $hasher = [Security.Cryptography.SHA256]::Create()
    try {
        return ([BitConverter]::ToString($hasher.ComputeHash($stream))).Replace('-', '').ToLowerInvariant()
    } finally {
        $hasher.Dispose()
        $stream.Dispose()
    }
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
if ($preparedWorker) {
    if ($Target -notin @('Windows', 'Both')) { throw 'PreparedWhisperWorker requires a Windows release target.' }
    $PreparedWhisperWorker = $preparedWorker
    $ExpectedWorkerSha256 = $ExpectedWorkerSha256.ToLowerInvariant()
}
$previousCargoOffline = $env:CARGO_NET_OFFLINE
$previousCargokitOffline = $env:CARGOKIT_OFFLINE
Push-Location $repo
try {
    if ($Offline) {
        $env:CARGO_NET_OFFLINE = 'true'
        $env:CARGOKIT_OFFLINE = '1'
    }
    $dirty = @(& git status --porcelain)
    if ($LASTEXITCODE -ne 0) { throw 'Cannot read Git status' }
    if ($dirty.Count -gt 0) { throw 'Commit validated source before creating a release package.' }
    $commit = (& git rev-parse HEAD).Trim()
    # This preflight is common to both platforms and cannot be skipped with
    # SkipChecks: explicit-library tests cannot prove the default app loader.
    $defaultLoader = Read-ReleaseProof @('verify-default-loader', '--repo', $repo)
    # Verify source notices before any heavy build, including SkipChecks builds.
    # This records known texts and unresolved producer-source information; it
    # does not certify corresponding-source completeness or legal compliance.
    $runtimeNoticeSource = Read-RuntimeNoticeProof @('verify-source')
    if ($Target -in @('Windows', 'Both')) {
        foreach ($path in @($FFmpeg, $FFprobe, $InnoCompiler)) {
            if (!$path -or !(Test-Path -LiteralPath $path -PathType Leaf)) { throw 'Provide installed FFmpeg, FFprobe and InnoCompiler files before Windows packaging.' }
        }
        # Resolve before entering the Flutter directory.
        $FFmpeg = (Resolve-Path -LiteralPath $FFmpeg).ProviderPath
        $FFprobe = (Resolve-Path -LiteralPath $FFprobe).ProviderPath
        $InnoCompiler = (Resolve-Path -LiteralPath $InnoCompiler).ProviderPath
        if ($IncludeLocalModels) {
            foreach ($path in @($WhisperSourceDir, $VCRuntimeDirectory)) {
                if (!$path -or !(Test-Path -LiteralPath $path -PathType Container)) { throw 'IncludeLocalModels requires installed WhisperSourceDir and VCRuntimeDirectory.' }
            }
            if (!$OnnxRuntime -or !(Test-Path -LiteralPath $OnnxRuntime -PathType Leaf) -or (!$preparedWorker -and !$NativeBuildDir)) {
                throw 'IncludeLocalModels requires an existing OnnxRuntime and either an explicit NativeBuildDir or a verified PreparedWhisperWorker.'
            }
            $WhisperSourceDir = (Resolve-Path -LiteralPath $WhisperSourceDir).ProviderPath
            $VCRuntimeDirectory = (Resolve-Path -LiteralPath $VCRuntimeDirectory).ProviderPath
            $OnnxRuntime = (Resolve-Path -LiteralPath $OnnxRuntime).ProviderPath
            if ($NativeBuildDir) { $NativeBuildDir = [IO.Path]::GetFullPath($NativeBuildDir) }
            if (Test-Path -LiteralPath $CMake -PathType Leaf) { $CMake = (Resolve-Path -LiteralPath $CMake).ProviderPath }
        }
    }
    $nativeInputs = $null
    if ($Target -in @('Android', 'Both')) {
        if (!$AndroidSdk) { $AndroidSdk = $env:ANDROID_SDK_ROOT }
        foreach ($path in @($AndroidSdk, $JavaHome)) {
            if (!$path -or !(Test-Path -LiteralPath $path -PathType Container)) {
                throw 'Provide installed AndroidSdk and JavaHome paths before Android packaging.'
            }
        }
        $nativeInputs = Read-MediaProof @('check-jni-inputs', '--abi', 'arm64-v8a', '--abi', 'x86_64')
    }
    if (!$SkipChecks) {
        Invoke-Checked 'cargo' @('test', '--workspace', '--all-features')
        Invoke-Checked 'cargo' @('clippy', '--workspace', '--all-features', '--all-targets', '--', '-D', 'warnings')
    }
    Push-Location $app
    try {
        if ($Offline) { Invoke-Checked $Flutter @('pub', 'get', '--offline', '--enforce-lockfile') }
        else { Invoke-Checked $Flutter @('pub', 'get') }
        if (!$SkipChecks) {
            Invoke-Checked $Flutter @('analyze', '--no-pub')
            Invoke-Checked $Flutter @('test', '--no-pub')
        }
        New-Item -ItemType Directory -Path $output -Force | Out-Null
        $artifacts = @()
        $mediaNotices = @()
        $runtimeNotices = @()
        $androidSigning = $null
        $ctcRuntime = $null
        $windowsNative = $null
        $windowsInstaller = $null
        if ($Target -in @('Windows', 'Both')) {
            Invoke-Checked $Flutter @('build', 'windows', '--release', '--no-pub')
            $release = Join-Path $app 'build/windows/x64/runner/Release'
            $nativeJson = & (Join-Path $PSScriptRoot 'prepare-windows-native.ps1') -ReleaseDir $release `
                -WhisperSourceDir $WhisperSourceDir -NativeBuildDir $NativeBuildDir -OnnxRuntime $OnnxRuntime `
                -PreparedWhisperWorker $PreparedWhisperWorker -ExpectedWorkerSha256 $ExpectedWorkerSha256 `
                -FFmpeg $FFmpeg -FFprobe $FFprobe -VCRuntimeDirectory $VCRuntimeDirectory -CMake $CMake `
                -IncludeLocalModels:$IncludeLocalModels -CudaToolkitRoot $CudaToolkitRoot -CudaArchitectures $CudaArchitectures
            $windowsNative = ($nativeJson -join "`n") | ConvertFrom-Json
            # Helper/tools and any explicitly included model runtime enter the
            # same recursive x64 PE and Debug-CRT gate as Flutter files.
            $null = Read-ReleaseProof @('verify-windows-contents',
                '--release-dir', $release,
                '--manifest', (Join-Path $app 'build/windows/x64/install_manifest.txt'))
            if ($IncludeLocalModels) { $null = Read-MediaProof @('copy-windows-notice', '--directory', $release) }
            $null = Read-RuntimeNoticeProof @('copy-windows', '--release-dir', $release)
            $zip = Join-Path $output "Linewise-geek-windows-x64-$($commit.Substring(0, 8)).zip"
            if (Test-Path -LiteralPath $zip) { throw 'Release archive already exists; preserve the previous artifact.' }
            Compress-Archive -Path (Join-Path $release '*') -DestinationPath $zip
            if ($IncludeLocalModels) { $mediaNotices += Read-MediaProof @('verify-windows-archive', '--archive', $zip) }
            $runtimeNotices += Read-RuntimeNoticeProof @('verify-windows-archive', '--archive', $zip)
            $artifacts += $zip
            $versionSource = Get-Content -Raw -LiteralPath (Join-Path $app 'pubspec.yaml')
            $versionMatch = [regex]::Match($versionSource, '(?m)^version:\s*(\d+\.\d+\.\d+)(?:\+(\d+))?\s*$')
            if (!$versionMatch.Success) { throw 'A numeric application version is required for the Windows installer.' }
            $installerVersion = $versionMatch.Groups[1].Value
            if ($versionMatch.Groups[2].Success) { $installerVersion += '.' + $versionMatch.Groups[2].Value }
            $artifactTag = $commit.Substring(0, 8)
            & (Join-Path $PSScriptRoot 'build-windows-installer.ps1') -PayloadDir $release -OutputDir $output `
                -Version $installerVersion -ProductFlavor Geek -ArtifactTag $artifactTag -InnoCompiler $InnoCompiler | Out-Host
            $installerReceipt = Join-Path $output "Linewise-geek-windows-x64-$artifactTag-setup.json"
            if (!(Test-Path -LiteralPath $installerReceipt -PathType Leaf)) { throw 'Windows installer receipt is missing.' }
            $windowsInstaller = Get-Content -Raw -LiteralPath $installerReceipt | ConvertFrom-Json
            if ($windowsInstaller.compiler_exit_code -ne 0 -or !(Test-Path -LiteralPath $windowsInstaller.artifact -PathType Leaf)) {
                throw 'Windows installer compilation did not produce a successful artifact.'
            }
            $artifacts += $windowsInstaller.artifact
        }
        if ($Target -in @('Android', 'Both')) {
            $previousJavaHome = $env:JAVA_HOME
            $previousAndroidHome = $env:ANDROID_HOME
            try {
                $env:JAVA_HOME = $JavaHome
                $env:ANDROID_HOME = $AndroidSdk
                Invoke-Checked $Flutter @('build', 'apk', '--release', '--no-pub', '--target-platform', 'android-arm64,android-x64')
            } finally {
                $env:JAVA_HOME = $previousJavaHome
                $env:ANDROID_HOME = $previousAndroidHome
            }
            $apk = Join-Path $app 'build/app/outputs/flutter-apk/app-release.apk'
            if (!(Test-Path -LiteralPath $apk)) { throw 'Release APK missing' }
            & (Join-Path $PSScriptRoot 'verify-android-apk.ps1') -ApkPath $apk -RequiredAbis @('arm64-v8a', 'x86_64') -RequireWhisper
            $androidMedia = Read-MediaProof @('verify-apk-media', '--apk', $apk, '--abi', 'arm64-v8a', '--abi', 'x86_64')
            # CTC runtime identity is independent of the unchanged Whisper
            # adapter recipe and is mandatory even when SkipChecks is supplied.
            $ctcRuntime = Read-MediaProof @('verify-apk-ctc', '--apk', $apk, '--abi', 'arm64-v8a', '--abi', 'x86_64')
            $runtimeNotices += Read-RuntimeNoticeProof @('verify-apk', '--apk', $apk)
            $expectedInputs = ConvertTo-Json -InputObject @($nativeInputs.native_inputs) -Depth 16 -Compress
            $packagedInputs = ConvertTo-Json -InputObject @($androidMedia.packaged_native_inputs) -Depth 16 -Compress
            if ($expectedInputs -ne $packagedInputs) { throw 'Native inputs changed during the release build.' }
            $mediaNotices += $androidMedia.notice
            $signingArguments = @('check-apk-signature', '--apk', $apk, '--sdk', $AndroidSdk, '--java-home', $JavaHome)
            if ($ExpectedAndroidCertificateSha256) {
                $signingArguments += @('--expected-certificate-sha256', $ExpectedAndroidCertificateSha256)
            }
            $androidSigning = Read-MediaProof $signingArguments
            $destination = Join-Path $output "Linewise-geek-android-$($commit.Substring(0, 8)).apk"
            if (Test-Path -LiteralPath $destination) { throw 'Release APK already exists; preserve the previous artifact.' }
            Copy-Item -LiteralPath $apk -Destination $destination
            $artifacts += $destination
        }
        $endingLoader = Read-ReleaseProof @('verify-default-loader', '--repo', $repo)
        if ((ConvertTo-Json $defaultLoader -Depth 8 -Compress) -ne (ConvertTo-Json $endingLoader -Depth 8 -Compress)) {
            throw 'Default loader inputs changed during packaging; retain artifacts without publishing a manifest.'
        }
        $endingRuntimeNoticeSource = Read-RuntimeNoticeProof @('verify-source')
        if ((ConvertTo-Json $runtimeNoticeSource -Depth 8 -Compress) -ne (ConvertTo-Json $endingRuntimeNoticeSource -Depth 8 -Compress)) {
            throw 'Runtime notice source changed during packaging; retain artifacts without publishing a manifest.'
        }
        $endingCommit = (& git rev-parse HEAD).Trim()
        $endingChanges = @(& git status --porcelain)
        if ($LASTEXITCODE -ne 0 -or $endingCommit -ne $commit -or $endingChanges.Count -gt 0) {
            throw 'Source changed during packaging; artifacts are retained, but no validated release manifest will be published.'
        }
        $manifest = [ordered]@{
            commit = $commit
            created_utc = [DateTime]::UtcNow.ToString('o')
            target = $Target
            checks_skipped = [bool]$SkipChecks
            offline_dependencies = [bool]$Offline
            default_loader = $defaultLoader
            native_inputs = $nativeInputs
            media_notices = $mediaNotices
            runtime_notice_source = $runtimeNoticeSource
            runtime_notices = $runtimeNotices
            # Public certificate proof distinguishes development signing from a
            # confirmed distribution identity; the script never reads a key.
            android_signing = $androidSigning
            ctc_runtime = $ctcRuntime
            windows_local_models_requested = [bool]$IncludeLocalModels
            windows_native = $windowsNative
            windows_installer = $windowsInstaller
            artifacts = @($artifacts | ForEach-Object {
                [ordered]@{ name = [IO.Path]::GetFileName($_); bytes = (Get-Item -LiteralPath $_).Length; sha256 = Get-ReleaseDigest $_ }
            })
        }
        $manifest | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $output "manifest-$($commit.Substring(0, 8))-$Target.json") -Encoding utf8
        $manifest | ConvertTo-Json -Depth 6
    } finally { Pop-Location }
} finally {
    Pop-Location
    $env:CARGO_NET_OFFLINE = $previousCargoOffline
    $env:CARGOKIT_OFFLINE = $previousCargokitOffline
}
