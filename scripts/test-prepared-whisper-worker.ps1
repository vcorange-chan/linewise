# Developer-only controlled script checks. No Cargo, CMake, SDK, model or
# release package is executed; only the actual assembly statements are evaluated
# with an explicit native-command substitute and owned synthetic files.
$ErrorActionPreference = 'Stop'
$repository = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$root = Join-Path $repository ('target/prepared-worker-tests/' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $root -Force | Out-Null
$checks = [Collections.Generic.List[string]]::new()
function Assert([bool]$Condition, [string]$Name) {
    if (!$Condition) { throw "Check failed: $Name" }
    $script:checks.Add($Name)
}
function Reject([scriptblock]$Action, [string]$Pattern, [string]$Name) {
    $rejected = $false
    try { $null = & $Action } catch {
        if ($_.Exception.Message -notmatch $Pattern) { throw }
        $rejected = $true
    }
    Assert $rejected $Name
}
function Parse([string]$File) {
    $tokens = $null; $errors = $null
    $ast = [Management.Automation.Language.Parser]::ParseFile($File, [ref]$tokens, [ref]$errors)
    if ($errors.Count) { throw ($errors | Out-String) }
    return $ast
}
function Write-Input([string]$Path, [string]$Text = 'controlled-format-input') {
    New-Item -ItemType Directory -Path ([IO.Path]::GetDirectoryName($Path)) -Force | Out-Null
    [IO.File]::WriteAllText($Path, $Text)
    return $Path
}
$inputWorker = Write-Input (Join-Path $root 'inputs/worker.exe') 'controlled existing native worker bytes'
$inputHash = (Get-FileHash -LiteralPath $inputWorker -Algorithm SHA256).Hash.ToLowerInvariant()
$prepareFile = Join-Path $PSScriptRoot 'prepare-windows-native.ps1'
$buildFile = Join-Path $PSScriptRoot 'build-geek-release.ps1'
$prepare = Parse $prepareFile
$build = Parse $buildFile
foreach ($entry in @(@{name='prepare';ast=$prepare}, @{name='build';ast=$build})) {
    $definition = @($entry.ast.FindAll({param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Resolve-PreparedWhisperWorker'}, $true))
    Assert ($definition.Count -eq 1) ($entry.name + ' exposes exactly one prepared-input validator')
    . ([scriptblock]::Create($definition[0].Extent.Text))
    Assert ($null -eq (Resolve-PreparedWhisperWorker '' '' $false)) ($entry.name + ' ordinary cloud preparation unchanged')
    Reject { Resolve-PreparedWhisperWorker $inputWorker '' $true } 'provided together' ($entry.name + ' worker without hash rejected')
    Reject { Resolve-PreparedWhisperWorker '' $inputHash $true } 'provided together' ($entry.name + ' hash without worker rejected')
    Reject { Resolve-PreparedWhisperWorker $inputWorker $inputHash $false } 'requires IncludeLocalModels' ($entry.name + ' prepared input needs explicit local models')
    Reject { Resolve-PreparedWhisperWorker $inputWorker 'not-a-hash' $true } 'SHA256 hex' ($entry.name + ' malformed hash rejected')
    Reject { Resolve-PreparedWhisperWorker (Join-Path $root 'absent.exe') $inputHash $true } 'existing file' ($entry.name + ' missing worker rejected')
    Reject { Resolve-PreparedWhisperWorker $inputWorker ('0' * 64) $true } 'differs from ExpectedWorkerSha256' ($entry.name + ' wrong worker hash rejected')
    Assert ((Resolve-PreparedWhisperWorker $inputWorker $inputHash.ToUpperInvariant() $true) -eq (Resolve-Path -LiteralPath $inputWorker).ProviderPath) ($entry.name + ' exact worker accepted with uppercase digest')
}
# Keep source validation, copying and receipt production unchanged. Evaluate only
# the production suffix after inputs have been validated; test inputs below are
# synthetic and cannot certify CUDA, ORT, PE imports, notices or real packaging.
foreach ($name in @('Existing-File', 'Identity')) {
    $definition = $prepare.FindAll({param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name}, $true)
    . ([scriptblock]::Create($definition[0].Extent.Text))
}
$statements = @($prepare.EndBlock.Statements)
$start = 0
while ($start -lt $statements.Count -and $statements[$start].Extent.Text -notmatch '^Push-Location \$repo$') { $start++ }
Assert ($start -lt $statements.Count) 'production assembly suffix found without copying its logic'
$assembly = [scriptblock]::Create(($statements[$start..($statements.Count - 1)] | ForEach-Object {$_.Extent.Text}) -join "`n")
function Invoke-NativeChecked([string]$Executable, [string[]]$Arguments) {
    if ($Executable -eq 'controlled-cmake') {
        $script:commands.Add('cmake')
        if ($Arguments -contains '--build') { $null = Write-Input (Join-Path $buildDirectory 'Release/linewise-whisper-worker.exe') 'controlled compiled worker' }
        return
    }
    if ($Executable -ne 'controlled-cargo') { throw 'Unexpected real build command in controlled test' }
    $script:commands.Add('helper')
    if ($script:helperFailure) { throw 'controlled setup helper failure' }
    $null = Write-Input (Join-Path $repo 'target/x86_64-pc-windows-msvc/release/omp-setup.exe') 'controlled setup helper'
    if ($script:changeWorker) { [IO.File]::AppendAllText($preparedWorker, 'changed after verification') }
}
function Assemble([bool]$Prepared, [bool]$FailHelper = $false, [bool]$ChangeWorker = $false) {
    $repo = Join-Path $root ([guid]::NewGuid().ToString('N'))
    $release = Join-Path $repo 'Release'
    New-Item -ItemType Directory -Path $release -Force | Out-Null
    $buildDirectory = Join-Path $repo 'old-native-build'
    $sentinel = Write-Input (Join-Path $buildDirectory 'keep.txt') 'old build bytes must not change'
    $IncludeLocalModels = $true
    $CMake = 'controlled-cmake'; $Cargo = 'controlled-cargo'
    $workerInput = Write-Input (Join-Path $repo 'inputs/prepared.exe') 'per-case verified worker'
    $ExpectedWorkerSha256 = (Get-FileHash -LiteralPath $workerInput -Algorithm SHA256).Hash.ToLowerInvariant()
    $preparedWorker = if ($Prepared) { Resolve-PreparedWhisperWorker $workerInput $ExpectedWorkerSha256 $true } else { $null }
    $build = $buildDirectory
    $vendor = 'controlled-source'; $cudaRoot = 'controlled-cuda'; $CudaArchitectures = '89'
    $ffmpegFile = Write-Input (Join-Path $repo 'inputs/ffmpeg.exe')
    $ffprobeFile = Write-Input (Join-Path $repo 'inputs/ffprobe.exe')
    $ort = Write-Input (Join-Path $repo 'inputs/onnxruntime.dll')
    $crtNames = @('MSVCP140.dll','MSVCP140_1.dll','VCRUNTIME140.dll','VCRUNTIME140_1.dll')
    $crt = [ordered]@{}
    foreach ($name in $crtNames) { $crt[$name] = Write-Input (Join-Path $repo ('crt/' + $name)) }
    $whisperNotice = Write-Input (Join-Path $repo 'notices/whisper.txt')
    $ortLicense = Write-Input (Join-Path $repo 'notices/ort.txt')
    $ortNotices = Write-Input (Join-Path $repo 'notices/ort-thirdparty.txt')
    $cudaCopies = [ordered]@{}
    foreach ($name in @('cublas64_13.dll','cublasLt64_13.dll','notices/cuda/EULA.txt')) { $cudaCopies[$name] = Write-Input (Join-Path $repo ('cuda/' + $name)) }
    $nativeSources = @('native-source.cpp')
    $null = Write-Input (Join-Path $repo 'native-source.cpp') 'controlled native source snapshot'
    $sourceIdentity = [ordered]@{'native-source.cpp' = (Identity (Join-Path $repo 'native-source.cpp'))}
    $pin = 'controlled-source-pin'; $ortVersion = 'controlled-version'; $ortIdentity = @{synthetic=$true}; $cudaIdentity = @{synthetic=$true}
    $script:commands = [Collections.Generic.List[string]]::new()
    $script:helperFailure = $FailHelper; $script:changeWorker = $ChangeWorker
    if ($FailHelper) {
        Reject { & $assembly } 'controlled setup helper failure' 'prepared input still requires successful helper build'
        Assert (!(Test-Path -LiteralPath (Join-Path $release 'native-runtime.json'))) 'helper failure cannot publish a native receipt'
        return
    }
    if ($ChangeWorker) {
        Reject { & $assembly } 'worker changed before assembly' 'prepared bytes changed after preflight are rejected'
        Assert (!(Test-Path -LiteralPath (Join-Path $release 'native-runtime.json'))) 'changed prepared worker cannot publish a native receipt'
        return
    }
    $json = & $assembly
    $result = ($json -join "`n") | ConvertFrom-Json
    Assert ($script:commands.Contains('helper')) 'setup helper is built in every controlled local-model branch'
    Assert (($script:commands | Where-Object {$_ -eq 'cmake'}).Count -eq $(if ($Prepared) {0} else {2})) 'only prepared worker branch skips both CMake calls'
    Assert ([IO.File]::ReadAllText($sentinel) -eq 'old build bytes must not change') 'existing build sentinel preserved'
    Assert ($result.whisper_worker_preparation.strategy -eq $(if ($Prepared) {'verified-existing-worker'} else {'cmake-build'})) 'native manifest identifies the actual preparation strategy'
    Assert (![string]::IsNullOrWhiteSpace($result.whisper_worker_preparation.input_path)) 'native manifest retains the actual worker input path'
    foreach ($name in @('omp-setup.exe','tools/ffmpeg.exe','tools/ffprobe.exe','onnxruntime.dll','notices/cuda/EULA.txt','notices/linewise-media/whisper.cpp-LICENSE.txt','notices/onnxruntime-1.22.0/LICENSE.txt') + $crtNames) {
        Assert (Test-Path -LiteralPath (Join-Path $release $name) -PathType Leaf) ('assembly still includes ' + $name)
    }
    if ($Prepared) {
        Assert ($result.files.'linewise-whisper-worker.exe'.sha256 -eq $ExpectedWorkerSha256) 'copied worker SHA equals the explicit input digest'
        Assert ($result.whisper_worker_preparation.expected_sha256 -eq $ExpectedWorkerSha256) 'native manifest retains expected SHA'
        Assert (!(Test-Path -LiteralPath (Join-Path $buildDirectory 'Release'))) 'prepared path never populates or builds the old native tree'
    }
}
Assemble $true
Assemble $false
Assemble $true $true
Assemble $true $false $true
$buildText = $build.Extent.Text
foreach ($gate in @('verify-windows-contents','copy-windows-notice','copy-windows','verify-windows-archive','build-windows-installer.ps1')) {
    $commands = @($build.FindAll({param($n) $n -is [Management.Automation.Language.CommandAst] -and $n.Extent.Text.Contains($gate)}, $true))
    Assert ($commands.Count -gt 0) ('release retains ' + $gate)
    foreach ($command in $commands) {
        $parent = $command.Parent
        while ($null -ne $parent) {
            if ($parent -is [Management.Automation.Language.IfStatementAst]) {
                foreach ($clause in $parent.Clauses) { Assert (!$clause.Item1.Extent.Text.Contains('preparedWorker')) ('prepared input cannot bypass ' + $gate) }
            }
            $parent = $parent.Parent
        }
    }
}
Assert ($buildText.Contains('-PreparedWhisperWorker $PreparedWhisperWorker -ExpectedWorkerSha256 $ExpectedWorkerSha256')) 'release forwards the exact explicit worker and expected SHA'
Assert ($buildText.Contains("'PreparedWhisperWorker requires a Windows release target.'")) 'Android-only releases reject prepared Windows workers'
$prepareText = $prepare.Extent.Text
foreach ($guard in @('Whisper source differs from the fixed reviewed pin.','resolve-windows-onnx-runtime.ps1','CUDA redistribution license','Native worker sources changed during preparation.','Native runtime input changed while copying.')) {
    Assert ($prepareText.Contains($guard)) ('native preparation retains ' + $guard)
}
[ordered]@{passed=$checks.Count;failed=0;checks=@($checks);controlled_root=$root;actual_build_commands=0;model_inference=$false;sdk_execution=$false;production_pe_or_license_acceptance=$false} | ConvertTo-Json -Depth 6
