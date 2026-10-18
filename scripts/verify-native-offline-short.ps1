param(
    [Parameter(Mandatory=$true)][string]$Headless,
    [Parameter(Mandatory=$true)][string]$OnnxRuntime,
    [Parameter(Mandatory=$true)][string]$AlignmentModel,
    [Parameter(Mandatory=$true)][string]$Audio,
    [Parameter(Mandatory=$true)][string]$Text,
    [Parameter(Mandatory=$true)][string]$SentencesJson,
    [Parameter(Mandatory=$true)][string]$RequestId,
    [Parameter(Mandatory=$true)][string]$OutputDirectory,
    [string]$SileroModel,
    [ValidateRange(10,3600)][int]$TimeoutSeconds = 180
)
# Developer validation only. The application still uses its existing Rust queue.
# No Python invocation, API credentials, downloads, or producer-source mutation.
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$targetRoot = [IO.Path]::GetFullPath((Join-Path $repo 'target'))
$output = [IO.Path]::GetFullPath($OutputDirectory)
if (!$output.StartsWith($targetRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Validation output must be a new directory under this checkout target.'
}
if (Test-Path -LiteralPath $output) { throw 'Preserve prior validation output; choose a new directory.' }
if ($RequestId -notmatch '^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$') {
    throw 'Supply a saved UUID v7 for this logical run.'
}
function ExistingFile([string]$Path) {
    if (!(Test-Path -LiteralPath $Path -PathType Leaf)) { throw "Required input unavailable: $Path" }
    (Resolve-Path -LiteralPath $Path).ProviderPath
}
$Headless = ExistingFile $Headless
$OnnxRuntime = ExistingFile $OnnxRuntime
$AlignmentModel = ExistingFile $AlignmentModel
$Audio = ExistingFile $Audio
$Text = ExistingFile $Text
$SentencesJson = ExistingFile $SentencesJson
if ($SileroModel) { $SileroModel = ExistingFile $SileroModel }
$sentences = @(Get-Content -LiteralPath $SentencesJson -Raw | ConvertFrom-Json)
if ($sentences.Count -eq 0 -or @($sentences | Where-Object { $_ -isnot [string] -or [string]::IsNullOrWhiteSpace($_) }).Count -ne 0) {
    throw 'SentencesJson must contain the unchanged known original sentences as a JSON string array.'
}
$null = New-Item -ItemType Directory -Path $output
$bin = Join-Path $output 'bin'
$null = New-Item -ItemType Directory -Path $bin
$executable = Join-Path $bin 'linewise-headless.exe'
Copy-Item -LiteralPath $Headless -Destination $executable
Copy-Item -LiteralPath $OnnxRuntime -Destination (Join-Path $bin 'onnxruntime.dll')
foreach ($name in @('onnxruntime_providers_shared.dll','MSVCP140.dll','MSVCP140_1.dll','VCRUNTIME140.dll','VCRUNTIME140_1.dll')) {
    foreach ($directory in @([IO.Path]::GetDirectoryName($Headless),[IO.Path]::GetDirectoryName($OnnxRuntime))) {
        $dependency = Join-Path $directory $name
        if (Test-Path -LiteralPath $dependency -PathType Leaf) {
            Copy-Item -LiteralPath $dependency -Destination (Join-Path $bin $name)
            break
        }
    }
}
function SaveJson([string]$Path, $Value) {
    [IO.File]::WriteAllText($Path, (ConvertTo-Json -InputObject $Value -Depth 20 -Compress), [Text.UTF8Encoding]::new($false))
}
function InputIdentities {
    @(@($Headless,$OnnxRuntime,$AlignmentModel,$Audio,$Text,$SentencesJson,$SileroModel) |
        Where-Object { $_ } | ForEach-Object {
            [ordered]@{path=$_;bytes=(Get-Item -LiteralPath $_).Length;sha256=(Get-FileHash -LiteralPath $_ -Algorithm SHA256).Hash.ToLowerInvariant()}
        })
}
$inputsBefore = InputIdentities
SaveJson (Join-Path $output 'inputs-before.json') $inputsBefore
$sileroHash = if ($SileroModel) { ($inputsBefore | Where-Object path -eq $SileroModel).sha256 } else { $null }
function Rpc($Id, [string]$Method, $Params) {
    [ordered]@{jsonrpc='2.0';id=$Id;method=$Method;params=$Params}
}
$sourceHash = (Get-FileHash -LiteralPath $Text -Algorithm SHA256).Hash.ToLowerInvariant()
$config = [ordered]@{model_path=$AlignmentModel;job_root=(Join-Path $output 'jobs')}
if ($SileroModel) { $config.acoustic = @{model_path=$SileroModel} }
$request = @{idempotency_key=$RequestId;source_path=$Text;language='en';audio_path=$Audio}
$calls = @(
    (Rpc 1 'process_native_text_file' @{request=$request;config=$config}),
    (Rpc 2 'get_material' @{material_id=$sourceHash}),
    (Rpc 3 'workspace_command' @{course=@{material_id=$sourceHash}}),
    (Rpc 4 'workspace_command' @{playback=@{material_id=$sourceHash;intent=@{snapshot=@{}}}})
)
$rpcFile = Join-Path $output 'request.rpc.jsonl'
$lines = @($calls | ForEach-Object { ConvertTo-Json -InputObject $_ -Depth 20 -Compress })
[IO.File]::WriteAllLines($rpcFile, $lines, [Text.UTF8Encoding]::new($false))
$replay = Join-Path $output 'semantic-fixture.json'
SaveJson $replay @(@{sentences=$sentences})
$emptyReplay = Join-Path $output 'empty-fixture.json'
SaveJson $emptyReplay @()
$db = Join-Path $output 'state.sqlite'
$startInfo = [Diagnostics.ProcessStartInfo]::new()
$startInfo.FileName = $executable
$startInfo.UseShellExecute = $false
$startInfo.CreateNoWindow = $true
$startInfo.RedirectStandardOutput = $true
$startInfo.RedirectStandardError = $true
$startInfo.WorkingDirectory = $bin
# Native-only executable discovery. This changes only the owned test process.
$startInfo.Environment['PATH'] = Join-Path $env:SystemRoot 'System32'
$startInfo.Environment.Remove('PYTHONPATH') | Out-Null
$startInfo.Environment.Remove('PYTHONHOME') | Out-Null
foreach ($argument in @('--db',$db,'--script',$rpcFile)) { $startInfo.ArgumentList.Add($argument) }
$startInfo.ArgumentList.Add('--replay')
$startInfo.ArgumentList.Add($replay)
function RunOnce([string]$Name) {
    $started = [DateTime]::UtcNow.ToString('o')
    $freeKiB = [UInt64](Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory
    SaveJson (Join-Path $output "$Name.preflight.json") @{utc=$started;free_kib=$freeKiB;model_start_floor_gib=3.5}
    if ($Name -eq 'initial' -and $freeKiB -lt 3.5 * 1MB) {
        throw 'Available memory is below the agreed 3.5 GiB model-start floor; no model was started.'
    }
    $actor = [Diagnostics.Process]::new()
    $actor.StartInfo = $startInfo
    if (!$actor.Start()) { throw 'Could not start the owned validation executable.' }
    $stdout = $actor.StandardOutput.ReadToEndAsync()
    $stderr = $actor.StandardError.ReadToEndAsync()
    $samples = [Collections.Generic.List[object]]::new()
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $exited = $false
    while ($timer.Elapsed.TotalSeconds -lt $TimeoutSeconds) {
        if ($actor.WaitForExit(200)) { $exited=$true; break }
        try {
            $actor.Refresh()
            $samples.Add(@{elapsed_ms=$timer.ElapsedMilliseconds;working_bytes=$actor.WorkingSet64;reported_peak_working_bytes=$actor.PeakWorkingSet64})
        } catch { if (!$actor.HasExited) { throw } }
    }
    if (!$exited) { $actor.Kill($true); $actor.WaitForExit() }
    $out = $stdout.GetAwaiter().GetResult()
    $err = $stderr.GetAwaiter().GetResult()
    [IO.File]::WriteAllText((Join-Path $output "$Name.stdout.jsonl"),$out,[Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText((Join-Path $output "$Name.stderr.log"),$err,[Text.UTF8Encoding]::new($false))
    $exitCode = $actor.ExitCode
    $actor.Dispose()
    SaveJson (Join-Path $output "$Name.process.json") ([ordered]@{started_utc=$started;ended_utc=[DateTime]::UtcNow.ToString('o');exit_code=$exitCode;finished_before_timeout=$exited;owned_process_exited=$true})
    SaveJson (Join-Path $output "$Name.memory.json") $samples.ToArray()
    if (!$exited -or $exitCode -ne 0) { throw "$Name did not finish successfully; preserve its logs." }
    $replies = @($out.Split([char]10) | Where-Object { ![string]::IsNullOrWhiteSpace($_) } | ForEach-Object { $_ | ConvertFrom-Json })
    if ($replies.Count -ne 4 -or @($replies | Where-Object { $_.error }).Count -ne 0) { throw "$Name returned an RPC error; inspect saved output." }
    if ($replies[0].result.material_id -ne $sourceHash -or $replies[2].result.reading_only -ne $false -or !$replies[3].result.audio_path) {
        throw "$Name did not produce a timed, locally playable course. Reading fallback is not an alignment pass."
    }
    if ($replies[1].result.raw.cues.Count -ne $sentences.Count) { throw "$Name changed original sentence count." }
    for ($index=0; $index -lt $sentences.Count; $index++) {
        if ($replies[1].result.raw.cues[$index].text -cne $sentences[$index]) { throw "$Name changed original text." }
        if ($replies[1].result.raw.cues[$index].words.Count -eq 0) { throw "$Name has no grounded word evidence." }
    }
    if ($SileroModel) {
        $aligned = @(Get-ChildItem -LiteralPath (Join-Path $output 'jobs') -Recurse -File -Filter 'response.json' | ForEach-Object {
            $value = Get-Content -LiteralPath $_.FullName -Raw | ConvertFrom-Json
            if ($value.status -eq 'aligned' -and $value.acoustic_boundaries) { $value }
        })
        if ($aligned.Count -ne 1) { throw "$Name has no unique saved acoustic alignment response." }
        $acoustic = $aligned[0].acoustic_boundaries
        if ($acoustic.recipe -notlike 'silero-onnx-16k-512-context64-state2x1x128-v1:*' -or
            $acoustic.model_sha256 -cne $sileroHash -or $acoustic.sentences.Count -ne $sentences.Count -or
            @($acoustic.sentences | Where-Object { $_.issues -contains 'acoustic_unavailable' }).Count -ne 0) {
            throw "$Name did not complete actual Silero refinement; optional fallback is not VAD acceptance."
        }
    }
    return ,$replies
}
$first = RunOnce 'initial'
$filesBefore = @(Get-ChildItem -LiteralPath (Join-Path $output 'jobs') -Recurse -File | Sort-Object FullName | ForEach-Object {
    [ordered]@{path=$_.FullName;bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()}
})
$startInfo.ArgumentList[$startInfo.ArgumentList.Count-1] = $emptyReplay
$second = RunOnce 'reopen'
$filesAfter = @(Get-ChildItem -LiteralPath (Join-Path $output 'jobs') -Recurse -File | Sort-Object FullName | ForEach-Object {
    [ordered]@{path=$_.FullName;bytes=$_.Length;sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()}
})
if ((ConvertTo-Json -InputObject $filesBefore -Depth 6 -Compress) -ne (ConvertTo-Json -InputObject $filesAfter -Depth 6 -Compress)) {
    throw 'Same UUID replay changed native artifacts; preserve both runs.'
}
if ((ConvertTo-Json -InputObject $first[1].result -Depth 20 -Compress) -ne (ConvertTo-Json -InputObject $second[1].result -Depth 20 -Compress)) {
    throw 'Same UUID replay changed the saved original material.'
}
$inputsAfter = InputIdentities
SaveJson (Join-Path $output 'inputs-after.json') $inputsAfter
if ((ConvertTo-Json -InputObject $inputsBefore -Depth 6 -Compress) -ne (ConvertTo-Json -InputObject $inputsAfter -Depth 6 -Compress)) {
    throw 'Original model/runtime/media/text inputs changed; preserve both snapshots.'
}
$receipt = [ordered]@{
    schema_version=1;status='passed';request_id=$RequestId;headless_sha256=(Get-FileHash -LiteralPath $executable -Algorithm SHA256).Hash.ToLowerInvariant()
    headless_source_binding_verified=$false
    ort_sha256=(Get-FileHash -LiteralPath (Join-Path $bin 'onnxruntime.dll') -Algorithm SHA256).Hash.ToLowerInvariant()
    material_id=$sourceHash;runtime_python_required=$false;child_path=$startInfo.Environment['PATH'];semantic_provider='explicit-offline-fixture'
    python_isolation='Owned child PATH limited to System32; host Python installation unchanged.'
    native_artifacts_unchanged_on_reopen=$true;original_material_unchanged_on_reopen=$true;silero_requested=[bool]$SileroModel
    input_files_unchanged=$true;silero_inference_confirmed=[bool]$SileroModel
    human_auditioned=$false;gui_or_android_verified=$false;native_files=$filesAfter
}
SaveJson (Join-Path $output 'result.json') $receipt
$receipt | ConvertTo-Json -Depth 8
