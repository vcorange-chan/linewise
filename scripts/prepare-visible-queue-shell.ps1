param(
    [Parameter(Mandatory)][string]$FixtureRoot,
    [Parameter(Mandatory)][string[]]$Inputs,
    [Parameter(Mandatory)][string]$VerifiedDll,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$VerifiedDllSha256,
    [ValidateRange(1024, 65535)][int]$Port = 18761,
    [string]$PrivateRoot = '',
    [string]$FlutterRoot = 'C:/Users/1/flutter-sdk',
    [switch]$Build
)

# Development-only full-shell fixture. Never installs or starts an App/peer.
$ErrorActionPreference = 'Stop'
$sourceCommit = 'b114cdd52e13d59549f02359253509fbe4e1d8ee'
$repo = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$target = (Resolve-Path -LiteralPath (Join-Path $repo 'target')).Path
$fixture = (Resolve-Path -LiteralPath $FixtureRoot).Path
$dll = (Resolve-Path -LiteralPath $VerifiedDll).Path
if (-not $fixture.StartsWith("$target\", [StringComparison]::OrdinalIgnoreCase) -or
    -not (Split-Path $fixture -Leaf).StartsWith('windows-visible-queue-')) {
    throw 'FixtureRoot must be an existing target/windows-visible-queue-* directory.'
}
if (-not $dll.StartsWith("$target\", [StringComparison]::OrdinalIgnoreCase) -or
    (Split-Path $dll -Leaf) -ne 'linewise_ffi.dll') {
    throw 'VerifiedDll must be a fixed target/linewise_ffi.dll artifact.'
}
$actualDllSha = (Get-FileHash -LiteralPath $dll -Algorithm SHA256).Hash.ToLowerInvariant()
if ($actualDllSha -ne $VerifiedDllSha256.ToLowerInvariant()) { throw 'Verified DLL hash mismatch.' }
$inputPaths = @($Inputs | ForEach-Object {
    $path = (Resolve-Path -LiteralPath $_).Path
    if (-not $path.StartsWith("$fixture\", [StringComparison]::OrdinalIgnoreCase) -or
        [IO.Path]::GetExtension($path) -ne '.srt') {
        throw 'Every explicit input must be an existing SRT inside FixtureRoot.'
    }
    $path
})
if ($inputPaths.Count -eq 0) { throw 'At least one explicit SRT is required.' }
if (-not $PrivateRoot) {
    $PrivateRoot = Join-Path (Split-Path $repo -Parent) 'working/queue-gui-b114cdd'
}
$private = [IO.Path]::GetFullPath($PrivateRoot)
if (Test-Path -LiteralPath $private) { throw 'PrivateRoot must be new; previous fixture trees are preserved.' }
$working = (Resolve-Path -LiteralPath (Join-Path (Split-Path $repo -Parent) 'working')).Path
if (-not $private.StartsWith("$working\", [StringComparison]::OrdinalIgnoreCase)) {
    throw 'PrivateRoot must be below OMP/working/.'
}
$archive = Join-Path $fixture 'source-b114cdd-app.zip'
if (Test-Path -LiteralPath $archive) { throw 'Source archive already exists; choose a fresh fixture directory.' }
& git -C $repo archive --format=zip "--output=$archive" $sourceCommit apps/linewise_app
if ($LASTEXITCODE -ne 0) { throw "git archive failed: $LASTEXITCODE" }
Expand-Archive -LiteralPath $archive -DestinationPath $private
$app = Join-Path $private 'apps/linewise_app'
$cmake = Join-Path $app 'rust_builder/windows/CMakeLists.txt'
Copy-Item -LiteralPath $cmake -Destination (Join-Path $fixture 'ffi-CMake.production.txt')
$cmakeDll = $dll.Replace('\', '/')
@"
cmake_minimum_required(VERSION 3.14)
# Private acceptance-only override: bundle verified Rust DLL, never build Rust.
file(SHA256 "$cmakeDll" actual_ffi_sha)
if(NOT actual_ffi_sha STREQUAL "$actualDllSha")
  message(FATAL_ERROR "Acceptance DLL changed since preparation")
endif()
set(linewise_ffi_bundled_libraries "$cmakeDll" PARENT_SCOPE)
"@ | Set-Content -LiteralPath $cmake -Encoding utf8
$defines = Join-Path $fixture 'dart-defines.json'
@{
    LINEWISE_QUEUE_ACCEPTANCE_ROOT = $fixture
    LINEWISE_QUEUE_ACCEPTANCE_DLL = $dll
    LINEWISE_QUEUE_ACCEPTANCE_PORT = "$Port"
    LINEWISE_QUEUE_ACCEPTANCE_INPUTS = ConvertTo-Json -InputObject $inputPaths -Compress
} | ConvertTo-Json | Set-Content -LiteralPath $defines -Encoding utf8
@{
    source_commit = $sourceCommit; private_app = $app; verified_dll = $dll
    verified_dll_sha256 = $actualDllSha; fixture_root = $fixture; port = $Port
    inputs = $inputPaths; dart_defines = $defines
    scope = 'Private complete Dart/native shell, fixed Rust DLL, synthetic loopback only; not a release-package verification.'
} | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $fixture 'shell-prepared.json') -Encoding utf8
Write-Output "Prepared private app: $app"
Write-Output "Peer (separate process): dart tool/queue_acceptance_peer.dart `"$fixture`" $Port hold-first"
if (-not $Build) {
    Write-Output "Build later from the private app: flutter pub get --offline"
    Write-Output "Then: flutter build windows --release --no-pub -t tool/queue_gui_acceptance.dart --dart-define-from-file=`"$defines`""
    return
}
Push-Location $app
try {
    & (Join-Path $FlutterRoot 'bin/flutter.bat') pub get --offline
    if ($LASTEXITCODE -ne 0) { throw "Offline pub failed: $LASTEXITCODE" }
    & (Join-Path $FlutterRoot 'bin/flutter.bat') build windows --release --no-pub -t tool/queue_gui_acceptance.dart "--dart-define-from-file=$defines"
    if ($LASTEXITCODE -ne 0) { throw "Private shell build failed: $LASTEXITCODE" }
    $bundled = Join-Path $app 'build/windows/x64/runner/Release/linewise_ffi.dll'
    if ((Get-FileHash -LiteralPath $bundled -Algorithm SHA256).Hash.ToLowerInvariant() -ne $actualDllSha) {
        throw 'Built private shell contains an unexpected DLL.'
    }
    Write-Output "Built, not started: $(Join-Path $app 'build/windows/x64/runner/Release/linewise_app.exe')"
} finally { Pop-Location }
