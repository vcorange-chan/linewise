# Build-time identity check. Windows ProductVersion contains a build timestamp,
# not the distribution's semantic version. Accept only the reviewed CPU DLL.
[CmdletBinding()]
param([Parameter(Mandatory = $true)][string]$OnnxRuntime)
$ErrorActionPreference = 'Stop'
$pin = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'windows-onnx-runtime.lock.json') | ConvertFrom-Json
if ($pin.schema_version -ne 1 -or $pin.package -ne 'onnxruntime' -or $pin.version -ne '1.22.0' -or
    $pin.platform -ne 'windows-x64-cpu') { throw 'Unsupported Windows ONNX Runtime build pin.' }
if (!(Test-Path -LiteralPath $OnnxRuntime -PathType Leaf)) { throw 'Provide the pinned ONNX Runtime 1.22.0 CPU DLL.' }
$path = (Resolve-Path -LiteralPath $OnnxRuntime).ProviderPath
$hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
if ($hash -ne $pin.dll_sha256) {
    throw "ONNX Runtime differs from the reviewed Windows 1.22.0 CPU DLL (SHA256 $hash). Use the locked distribution; update its pin and API checks for another binary."
}
[ordered]@{
    package = $pin.package
    version = $pin.version
    sha256 = $hash
    archive = $pin.archive
    archive_sha256 = $pin.archive_sha256
    windows_product_version = [Diagnostics.FileVersionInfo]::GetVersionInfo($path).ProductVersion
}
