param(
    [Parameter(Mandatory=$true)][string]$Worker,
    [Parameter(Mandatory=$true)][string]$Model,
    [Parameter(Mandatory=$true)][string]$Audio,
    [Parameter(Mandatory=$true)][string]$OutputDirectory,
    [ValidateRange(5,600)][int]$TimeoutSeconds = 120,
    [switch]$AllowLowMemory,
    [switch]$NoDevice
)
# Developer-only real-worker check: no network, model conversion, formal DB or install.
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '../..'))
$output = [IO.Path]::GetFullPath($OutputDirectory)
$target = [IO.Path]::GetFullPath((Join-Path $repo 'target'))
if (!$output.StartsWith($target + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw 'Output must be a new directory under this checkout target.' }
if (Test-Path -LiteralPath $output) { throw 'Choose a new output directory; preserve previous evidence.' }
foreach ($name in @('Worker','Model','Audio')) {
    $value = Get-Variable -Name $name -ValueOnly
    if (!(Test-Path -LiteralPath $value -PathType Leaf)) { throw "Missing $name input." }
    Set-Variable -Name $name -Value (Resolve-Path -LiteralPath $value).ProviderPath
}
function SaveJson([string]$Name, $Value) {
    [IO.File]::WriteAllText((Join-Path $output $Name), (ConvertTo-Json -InputObject $Value -Depth 30), [Text.UTF8Encoding]::new($false))
}
function Identity([string]$Path) {
    [ordered]@{path=$Path;bytes=(Get-Item -LiteralPath $Path).Length;sha256=(Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()}
}
# Read only the WAV container; never transform the source or trim its text.
$stream = [IO.File]::OpenRead($Audio)
$reader = [IO.BinaryReader]::new($stream)
try {
    if ([Text.Encoding]::ASCII.GetString($reader.ReadBytes(4)) -ne 'RIFF') { throw 'Expected RIFF WAV.' }
    $containerEnd = [uint64]$reader.ReadUInt32() + 8
    if ([Text.Encoding]::ASCII.GetString($reader.ReadBytes(4)) -ne 'WAVE') { throw 'Expected WAVE.' }
    $rate=0; $channels=0; $dataSize=0
    while ($stream.Position + 8 -le $containerEnd) {
        $kind=[Text.Encoding]::ASCII.GetString($reader.ReadBytes(4)); $size=[uint64]$reader.ReadUInt32(); $position=$stream.Position
        if ($position + $size -gt $containerEnd) { throw 'Invalid WAV chunk.' }
        if ($kind -eq 'fmt ') {
            if ($size -lt 16 -or $reader.ReadUInt16() -ne 1) { throw 'Expected PCM16 WAV.' }
            $channels=$reader.ReadUInt16(); $rate=$reader.ReadUInt32(); $null=$reader.ReadUInt32(); $align=$reader.ReadUInt16(); $bits=$reader.ReadUInt16()
            if ($bits -ne 16 -or $align -ne $channels * 2) { throw 'Expected PCM16 frame width.' }
        } elseif ($kind -eq 'data') { if ($dataSize) { throw 'Multiple PCM chunks.' }; $dataSize=$size }
        $stream.Position=$position + $size + ($size % 2)
    }
    if ($rate -lt 8000 -or $channels -lt 1 -or !$dataSize -or $dataSize % ($channels * 2)) { throw 'Invalid PCM input.' }
    $totalFrames=[uint64]($dataSize / ($channels * 2))
    if ($totalFrames -gt $rate * 30) { throw 'This check admits only one natural sample of at most 30 seconds.' }
} finally { $reader.Dispose(); $stream.Dispose() }
$freeBefore=[uint64](Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory * 1KB
if (!$AllowLowMemory -and $freeBefore -lt 3.5GB) { throw 'Below the 3.5 GiB model-start floor; a separate explicit one-run exception is required.' }
$null=New-Item -ItemType Directory -Path $output
$inputs=@((Identity $Worker),(Identity $Model),(Identity $Audio))
SaveJson 'inputs-before.json' $inputs
$execution=[ordered]@{id=[guid]::NewGuid().ToString();purpose='developer-short-cuda-worker'}
$planId=[guid]::NewGuid().ToString()
$plan=[ordered]@{version=1;sample_rate=$rate;channels=$channels;total_frames=$totalFrames;chunk_frames=([uint64]$rate * 30);language='en';context_policy='independent'}
$window=[ordered]@{index=0;start_frame=0;end_frame=$totalFrames}
$frames=@(
    [ordered]@{version=1;execution=$execution;plan_id=$planId;sequence=1;operation='load';body=@{pcm_path=$Audio;model_path=$Model;threads=1;plan=$plan;resume_start_frame=0}},
    [ordered]@{version=1;execution=$execution;plan_id=$planId;sequence=2;operation='next';body=@{window=$window;final_path=(Join-Path $output 'chunk-000000.json')}}
)
$lines=@($frames | ForEach-Object { ConvertTo-Json -InputObject $_ -Depth 20 -Compress })
[IO.File]::WriteAllLines((Join-Path $output 'request.jsonl'),$lines,[Text.UTF8Encoding]::new($false))
$info=[Diagnostics.ProcessStartInfo]::new()
$info.FileName=$Worker; $info.WorkingDirectory=$output; $info.UseShellExecute=$false; $info.CreateNoWindow=$true
$info.RedirectStandardInput=$true; $info.RedirectStandardOutput=$true; $info.RedirectStandardError=$true
$info.Environment['PATH']=Join-Path $env:SystemRoot 'System32'
if ($NoDevice) { $info.Environment['CUDA_VISIBLE_DEVICES']='-1' }
$actor=[Diagnostics.Process]::new(); $actor.StartInfo=$info
$samples=[Collections.Generic.List[object]]::new()
$gpu=[Collections.Generic.List[object]]::new()
$nvidia=Get-Command nvidia-smi -ErrorAction SilentlyContinue
$started=[DateTime]::UtcNow.ToString('o'); $timer=[Diagnostics.Stopwatch]::StartNew()
$exited=$false; $actualExit=$null; $ownedPid=$null; $stdout=''; $stderr=''; $runError=$null
try {
    if (!$actor.Start()) { throw 'Could not start owned worker.' }
    $ownedPid=$actor.Id
    $outTask=$actor.StandardOutput.ReadToEndAsync(); $errTask=$actor.StandardError.ReadToEndAsync()
    foreach ($line in $lines) { $actor.StandardInput.WriteLine($line) }
    $actor.StandardInput.Close()
    while ($timer.Elapsed.TotalSeconds -lt $TimeoutSeconds) {
        if ($actor.WaitForExit(200)) { $exited=$true; break }
        $processes=@(Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,WorkingSetSize,PrivatePageCount)
        $ids=[Collections.Generic.HashSet[uint32]]::new(); $null=$ids.Add([uint32]$ownedPid)
        do { $added=$false; foreach ($p in $processes) { if ($ids.Contains([uint32]$p.ParentProcessId) -and $ids.Add([uint32]$p.ProcessId)) { $added=$true } } } while ($added)
        $owned=@($processes | Where-Object { $ids.Contains([uint32]$_.ProcessId) })
        $free=[uint64](Get-CimInstance Win32_OperatingSystem).FreePhysicalMemory * 1KB
        $working=($owned | Measure-Object -Property WorkingSetSize -Sum).Sum; $private=($owned | Measure-Object -Property PrivatePageCount -Sum).Sum
        $samples.Add([ordered]@{elapsed_ms=$timer.ElapsedMilliseconds;free_physical_bytes=$free;tree_working_bytes=$working;tree_private_bytes=$private;tree_process_count=$owned.Count})
        if ($nvidia) {
            $measure=& $nvidia.Source '--query-gpu=timestamp,memory.used,utilization.gpu' '--format=csv,noheader,nounits' 2>$null
            if ($LASTEXITCODE -eq 0) { $gpu.Add([ordered]@{elapsed_ms=$timer.ElapsedMilliseconds;global_gpu_measurement=$measure}) }
        }
    }
    if (!$exited) { $actor.Kill($true); $actor.WaitForExit() }
    $stdout=$outTask.GetAwaiter().GetResult(); $stderr=$errTask.GetAwaiter().GetResult(); $actualExit=$actor.ExitCode
} catch { $runError=$_.Exception.Message } finally {
    if ($ownedPid -and !$actor.HasExited) { $actor.Kill($true); $actor.WaitForExit() }
    if ($ownedPid -and $null -eq $actualExit) { $actualExit=$actor.ExitCode }
    if ($outTask) { $stdout=$outTask.GetAwaiter().GetResult() }
    if ($errTask) { $stderr=$errTask.GetAwaiter().GetResult() }
    $actor.Dispose()
    [IO.File]::WriteAllText((Join-Path $output 'stdout.jsonl'),$stdout,[Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText((Join-Path $output 'stderr.log'),$stderr,[Text.UTF8Encoding]::new($false))
    SaveJson 'memory.json' $samples.ToArray(); SaveJson 'gpu.json' $gpu.ToArray()
}
$after=@((Identity $Worker),(Identity $Model),(Identity $Audio)); SaveJson 'inputs-after.json' $after
$unchanged=(ConvertTo-Json -InputObject $inputs -Depth 10 -Compress) -ceq (ConvertTo-Json -InputObject $after -Depth 10 -Compress)
$acks=@($stdout.Split([char]10) | Where-Object { ![string]::IsNullOrWhiteSpace($_) } | ForEach-Object { $_ | ConvertFrom-Json })
$rawPath=Join-Path $output 'chunk-000000.json'; $rawExists=Test-Path -LiteralPath $rawPath -PathType Leaf
$backend=$null; $policy=$null; $segments=@(); $wordCount=0; $rawHashMatches=$false; $complete=$false
if ($rawExists) {
    $raw=Get-Content -Raw -LiteralPath $rawPath | ConvertFrom-Json
    $response=$raw.response; $backend=$response.runtime.backend; $policy=$response.runtime.backend_policy; $complete=$response.runtime.complete
    $segments=@($response.segments); foreach ($segment in $segments) { $wordCount+=@($segment.words).Count }
    # Use exact nested response bytes: the worker appends this property last.
    $rawBytes=[IO.File]::ReadAllText($rawPath); $marker=',"response":'; $at=$rawBytes.IndexOf($marker,[StringComparison]::Ordinal)
    if ($at -ge 0) { $responseBytes=[Text.Encoding]::UTF8.GetBytes($rawBytes.Substring($at+$marker.Length,$rawBytes.Length-$at-$marker.Length-1)); $digest=[Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($responseBytes)).ToLowerInvariant(); $rawHashMatches=$digest -ceq $raw.response_sha256 }
}
$ackMatches=($acks.Count -eq 2)
if ($ackMatches) { for ($i=0;$i -lt 2;$i++) { if ((ConvertTo-Json -InputObject $acks[$i].execution -Compress) -cne (ConvertTo-Json -InputObject $execution -Compress) -or $acks[$i].version -ne 1 -or $acks[$i].sequence -ne $i+1 -or $acks[$i].operation -cne $frames[$i].operation -or $acks[$i].status -cne 'ok' -or $null -ne $acks[$i].code -or $acks[$i].plan_id -cne $planId) { $ackMatches=$false } } }
$passed=if ($NoDevice) { !$runError -and $exited -and $actualExit -eq 3 -and $acks.Count -eq 0 -and !$rawExists -and $unchanged } else { !$runError -and $exited -and $actualExit -eq 0 -and $ackMatches -and $rawExists -and $complete -and $backend -ceq 'cuda' -and $policy -ceq 'cuda-required-v1' -and $rawHashMatches -and $unchanged }
$summary=[ordered]@{schema_version=1;case=$(if($NoDevice){'no-device-load'}else{'positive-real-model'});passed=$passed;started_utc=$started;ended_utc=[DateTime]::UtcNow.ToString('o');elapsed_seconds=$timer.Elapsed.TotalSeconds;owned_pid=$ownedPid;actual_exit=$actualExit;finished_before_timeout=$exited;owned_process_exited=$true;input_identities_unchanged=$unchanged;audio_seconds=($totalFrames/[double]$rate);sample_rate=$rate;channels=$channels;frames=$totalFrames;low_memory_one_run_exception=[bool]$AllowLowMemory;free_physical_before_bytes=$freeBefore;observed_min_free_physical_bytes=($samples | ForEach-Object { $_.free_physical_bytes } | Measure-Object -Minimum).Minimum;observed_max_tree_working_bytes=($samples | ForEach-Object { $_.tree_working_bytes } | Measure-Object -Maximum).Maximum;observed_max_tree_private_bytes=($samples | ForEach-Object { $_.tree_private_bytes } | Measure-Object -Maximum).Maximum;memory_samples=$samples.Count;gpu_samples=$gpu.Count;gpu_scope='Global device memory/utilization samples; unrelated desktop GPU work may contribute';child_path='System32 only';system_environment_modified=$false;cuda_mask=$(if($NoDevice){'owned process CUDA_VISIBLE_DEVICES=-1'}else{'inherited'});ack_count=$acks.Count;ack_contract_matched=$ackMatches;published_raw=$rawExists;response_sha256_matched=$rawHashMatches;backend=$backend;backend_policy=$policy;segment_count=$segments.Count;word_count=$wordCount;word_evidence=$(if($rawExists){$response.runtime.word_evidence}else{$null});model_inference=(!$NoDevice -and $complete);formal_db_modified=$false;cloud_requests=0;gui_or_installation_acceptance=$false;run_error=$runError}
SaveJson 'summary.json' $summary
$summary | ConvertTo-Json -Depth 20
if (!$passed) { throw 'CUDA worker short check did not pass; inspect preserved evidence.' }