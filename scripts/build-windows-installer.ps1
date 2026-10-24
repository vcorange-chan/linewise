# Compile an already validated Windows payload; never installs or launches it.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$PayloadDir,
    [Parameter(Mandatory = $true)][string]$OutputDir,
    [Parameter(Mandatory = $true)]
    [ValidatePattern('^\d+\.\d+\.\d+(\.\d+)?$')][string]$Version,
    [ValidateSet('Geek', 'Commercial')][string]$ProductFlavor = 'Geek',
    [ValidatePattern('^[^"{}\r\n]+$')][string]$ProductName,
    [ValidatePattern('^[A-Za-z0-9._-]+\.exe$')][string]$AppExecutable = 'linewise_app.exe',
    [ValidatePattern('^[A-Za-z0-9._-]+$')][string]$ArtifactTag,
    [string]$InnoCompiler
)
$ErrorActionPreference = 'Stop'
$payload = (Resolve-Path -LiteralPath $PayloadDir).ProviderPath
if (!(Test-Path -LiteralPath $payload -PathType Container)) {
    throw 'PayloadDir must be an already validated Windows release directory.'
}
foreach ($relative in @($AppExecutable, 'omp-setup.exe',
        'tools/ffmpeg.exe', 'tools/ffprobe.exe')) {
    if (!(Test-Path -LiteralPath (Join-Path $payload $relative) -PathType Leaf)) {
        throw "Windows installer payload is missing $relative"
    }
}
if (!$ProductName) {
    $ProductName = if ($ProductFlavor -eq 'Geek') { 'Linewise 极客版' } else { 'Linewise' }
}
if (!$ArtifactTag) { $ArtifactTag = $Version }
$flavor = $ProductFlavor.ToLowerInvariant()
$output = [IO.Path]::GetFullPath($OutputDir)
$baseName = "Linewise-$flavor-windows-x64-$ArtifactTag-setup"
$artifact = Join-Path $output "$baseName.exe"
$receipt = Join-Path $output "$baseName.json"
foreach ($existing in @($artifact, $receipt)) {
    if (Test-Path -LiteralPath $existing) {
        throw 'Installer output already exists; preserve it and choose another ArtifactTag.'
    }
}

if ($InnoCompiler) {
    $compiler = (Resolve-Path -LiteralPath $InnoCompiler).ProviderPath
} else {
    $found = Get-Command ISCC.exe -ErrorAction SilentlyContinue
    if ($found) { $compiler = $found.Source } else {
        $compiler = @(
            'C:/Program Files (x86)/Inno Setup 6/ISCC.exe',
            'C:/Program Files/Inno Setup 6/ISCC.exe',
            'C:/Program Files (x86)/Inno Setup 7/ISCC.exe',
            'C:/Program Files/Inno Setup 7/ISCC.exe'
        ) | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    }
}
if (!$compiler -or !(Test-Path -LiteralPath $compiler -PathType Leaf)) {
    throw 'Inno Setup 6.3+ ISCC.exe is required. Supply -InnoCompiler; this script does not download tools.'
}
New-Item -ItemType Directory -Path $output -Force | Out-Null
$source = Join-Path $PSScriptRoot 'windows-installer.iss'
$appIcon = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '../brand/windows/app_icon.ico')).ProviderPath
$arguments = @(
    "/DPayloadDir=$payload", "/DOutputDir=$output", "/DProductFlavor=$flavor",
    "/DProductName=$ProductName", "/DProductVersion=$Version",
    "/DOutputBase=$baseName", "/DAppExecutable=$AppExecutable", "/DAppIcon=$appIcon", $source
)
& $compiler @arguments
$actualExit = $LASTEXITCODE
if ($actualExit -ne 0) { throw "Inno Setup compilation failed with exit code $actualExit" }
if (!(Test-Path -LiteralPath $artifact -PathType Leaf)) {
    throw 'ISCC returned success without the expected installer artifact.'
}
$file = Get-Item -LiteralPath $artifact
$result = [ordered]@{
    product_flavor = $flavor
    product_name = $ProductName
    version = $Version
    payload_directory = $payload
    compiler = $compiler
    compiler_exit_code = $actualExit
    app_icon_sha256 = (Get-FileHash -LiteralPath $appIcon -Algorithm SHA256).Hash.ToLowerInvariant()
    script_sha256 = (Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash.ToLowerInvariant()
    artifact = $file.FullName
    byte_len = $file.Length
    sha256 = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
    installation_executed = $false
}
$json = $result | ConvertTo-Json -Depth 4
[IO.File]::WriteAllText($receipt, $json, [Text.UTF8Encoding]::new($false))
$json
