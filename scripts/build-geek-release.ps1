param(
    [ValidateSet('Windows', 'Android', 'Both')][string]$Target = 'Both',
    [string]$Flutter = 'flutter',
    [switch]$SkipChecks
)
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$app = Join-Path $repo 'apps/linewise_app'
$output = Join-Path $repo 'target/geek-release'
function Invoke-Checked([string]$Executable, [string[]]$Arguments) {
    & $Executable @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Executable failed with exit code $LASTEXITCODE" }
}
Push-Location $repo
try {
    $dirty = @(& git status --porcelain)
    if ($LASTEXITCODE -ne 0) { throw 'Cannot read Git status' }
    if ($dirty.Count -gt 0) { throw 'Commit validated source before creating a release package.' }
    $commit = (& git rev-parse HEAD).Trim()
    if (!$SkipChecks) {
        Invoke-Checked 'cargo' @('test', '--workspace', '--all-features')
        Invoke-Checked 'cargo' @('clippy', '--workspace', '--all-features', '--all-targets', '--', '-D', 'warnings')
    }
    Push-Location $app
    try {
        Invoke-Checked $Flutter @('pub', 'get')
        if (!$SkipChecks) {
            Invoke-Checked $Flutter @('analyze', '--no-pub')
            Invoke-Checked $Flutter @('test', '--no-pub')
        }
        New-Item -ItemType Directory -Path $output -Force | Out-Null
        $artifacts = @()
        if ($Target -in @('Windows', 'Both')) {
            Invoke-Checked $Flutter @('build', 'windows', '--release', '--no-pub')
            $release = Join-Path $app 'build/windows/x64/runner/Release'
            foreach ($required in @('linewise_app.exe', 'linewise_ffi.dll', 'flutter_windows.dll', 'data')) {
                if (!(Test-Path -LiteralPath (Join-Path $release $required))) { throw "Missing Windows release component: $required" }
            }
            $zip = Join-Path $output "OMP-geek-windows-x64-$($commit.Substring(0, 8)).zip"
            if (Test-Path -LiteralPath $zip) { throw 'Release archive already exists; preserve the previous artifact.' }
            Compress-Archive -Path (Join-Path $release '*') -DestinationPath $zip
            $artifacts += $zip
        }
        if ($Target -in @('Android', 'Both')) {
            Invoke-Checked $Flutter @('build', 'apk', '--release', '--no-pub', '--target-platform', 'android-arm64,android-x64')
            $apk = Join-Path $app 'build/app/outputs/flutter-apk/app-release.apk'
            if (!(Test-Path -LiteralPath $apk)) { throw 'Release APK missing' }
            & (Join-Path $PSScriptRoot 'verify-android-apk.ps1') -ApkPath $apk -RequiredAbis @('arm64-v8a', 'x86_64')
            $destination = Join-Path $output "OMP-geek-android-$($commit.Substring(0, 8)).apk"
            if (Test-Path -LiteralPath $destination) { throw 'Release APK already exists; preserve the previous artifact.' }
            Copy-Item -LiteralPath $apk -Destination $destination
            $artifacts += $destination
        }
        $manifest = [ordered]@{
            commit = $commit
            created_utc = [DateTime]::UtcNow.ToString('o')
            target = $Target
            checks_skipped = [bool]$SkipChecks
            # Android geek APK uses the local signing configuration; store publication is separate.
            artifacts = @($artifacts | ForEach-Object {
                [ordered]@{ name = [IO.Path]::GetFileName($_); bytes = (Get-Item -LiteralPath $_).Length; sha256 = (Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash.ToLowerInvariant() }
            })
        }
        $manifest | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath (Join-Path $output "manifest-$($commit.Substring(0, 8))-$Target.json") -Encoding utf8
        $manifest | ConvertTo-Json -Depth 6
    } finally { Pop-Location }
} finally { Pop-Location }
