# Developer control: real reviewed 1.22.0 DLL versus a real different DLL.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$PinnedRuntime,
    [Parameter(Mandatory = $true)][string]$OtherRuntime
)
$ErrorActionPreference = 'Stop'
$resolver = Join-Path $PSScriptRoot 'resolve-windows-onnx-runtime.ps1'
$before = (Get-FileHash -LiteralPath $PinnedRuntime -Algorithm SHA256).Hash
$accepted = & $resolver -OnnxRuntime $PinnedRuntime
if ($accepted.version -ne '1.22.0' -or $accepted.windows_product_version -ne '1.22.20250508.5.f217402') {
    throw 'The official 1.22.0 control did not preserve semantic and Windows build versions independently.'
}
if ((Get-FileHash -LiteralPath $OtherRuntime -Algorithm SHA256).Hash -eq $before) { throw 'The negative control must be a different actual DLL.' }
$rejected = $false
try { $null = & $resolver -OnnxRuntime $OtherRuntime } catch {
    if ($_.Exception.Message -notmatch 'differs from the reviewed') { throw }
    $rejected = $true
}
if (!$rejected) { throw 'An unreviewed DLL was accepted.' }
if ((Get-FileHash -LiteralPath $PinnedRuntime -Algorithm SHA256).Hash -ne $before) { throw 'Positive control input changed.' }
[ordered]@{ passed = 2; failed = 0; accepted = $accepted; other_runtime_rejected = $true; runtime_python_required = $false } | ConvertTo-Json -Depth 4
