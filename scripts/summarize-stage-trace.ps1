param([Parameter(Mandatory=$true)][string]$ControlRoot)
# Summarize only the metadata trace emitted after SQLite fencing/commit.
# GUI poll observations remain separate and never substitute for callback time.
$ErrorActionPreference='Stop'
$ControlRoot=[IO.Path]::GetFullPath($ControlRoot)
$base=[IO.Path]::GetFullPath('D:/Projects/Linewise-artifacts/validation/')
if(-not $ControlRoot.StartsWith($base,[StringComparison]::OrdinalIgnoreCase)){throw 'Private D-drive validation root required'}
$tracePath=Join-Path $ControlRoot 'stage-trace.jsonl'
if(-not(Test-Path -LiteralPath $tracePath)){throw 'No persisted stage trace; do not substitute GUI poll timestamps'}
$rows=[Collections.Generic.List[object]]::new();$invalid=0
foreach($line in [IO.File]::ReadAllLines($tracePath)){
  if(-not $line.Trim()){continue}
  try{$rows.Add(($line|ConvertFrom-Json))}catch{$invalid++}
}
$ordered=@($rows|Sort-Object callback_utc_ms,committed_utc_ms)
$regions=[Collections.Generic.List[object]]::new();$open=@{}
foreach($row in @($ordered|Where-Object observation_kind -eq 'stage')){
  $batch=if($null -eq $row.batch){'all'}else{$row.batch.index}
  $key="$($row.process_id)|$($row.request_id)|$($row.generation)|$($row.stage)|$batch"
  if($row.activity -in @('running','waiting_for_provider') -and -not $open.ContainsKey($key)){$open[$key]=$row}
  if($row.activity -in @('completed','failed','stopped') -and $open.ContainsKey($key)){
    $start=$open[$key];$open.Remove($key)
    $scope=if($row.stage -eq 'alignment'){'CTC region may include configured Silero and local validation; not split inference clocks'}elseif($row.stage -eq 'acoustic'){'Independent Silero region including raw validation/application'}else{'Reported stage region; not pure provider inference'}
    $regions.Add(@{request_id=$row.request_id;generation=$row.generation;worker_owner=$row.worker_owner;process_id=$row.process_id;batch=$row.batch;stage=$row.stage;terminal=$row.activity;completed=$row.completed;total=$row.total;start_callback_utc_ms=$start.callback_utc_ms;end_callback_utc_ms=$row.callback_utc_ms;region_elapsed_ms=([double]$row.callback_monotonic_ns-[double]$start.callback_monotonic_ns)/1000000;start_commit_utc_ms=$start.committed_utc_ms;end_commit_utc_ms=$row.committed_utc_ms;scope=$scope})
  }
}
$streams=[Collections.Generic.List[object]]::new()
$groups=@($ordered|Where-Object observation_kind -eq 'text_stream'|Group-Object {"$($_.request_id)|$($_.generation)|$($_.call_id)"})
foreach($group in $groups){
  $samples=@($group.Group|Sort-Object stream_sequence)
  $first=$samples[0];$last=$samples[-1];$phases=[Collections.Generic.List[object]]::new();$prior=$null
  foreach($sample in $samples){
    if($sample.activity -ne $prior){
      $phases.Add(@{phase=$sample.activity;elapsed_ms=$sample.elapsed_ms;provider_snapshot_utc_ms=([double]$sample.started_at_ms+[double]$sample.elapsed_ms);persisted_callback_utc_ms=$sample.callback_utc_ms})
      $prior=$sample.activity
    }
  }
  $bytes=@($samples|Where-Object received_bytes -gt 0|Select-Object -First 1)
  $waiting=@($samples|Where-Object activity -eq 'waiting'|Select-Object -First 1)
  $terminal=$last.activity -in @('received','failed','stopped')
  $streams.Add(@{request_id=$first.request_id;generation=$first.generation;batch=$first.batch;call_id=$first.call_id;stage=$first.stage;model=$first.model;request_started_utc_ms=$first.started_at_ms;first_observed_bytes_elapsed_ms=($(if($bytes.Count){$bytes[0].elapsed_ms}else{$null}));phases=@($phases);terminal=$last.activity;request_elapsed_ms=$last.elapsed_ms;received_bytes=$last.received_bytes;received_sentences=$last.received_sentences;actual_send_observed_utc_ms=($(if($waiting.Count){[double]$waiting[0].started_at_ms+[double]$waiting[0].elapsed_ms}else{$null}));terminal_observed_utc_ms=($(if($terminal){[double]$last.started_at_ms+[double]$last.elapsed_ms}else{$null}));thinking_observed=(@($samples|Where-Object activity -eq 'thinking').Count -gt 0)})
}
$overlaps=[Collections.Generic.List[object]]::new()
for($i=0;$i -lt $streams.Count;$i++){for($j=$i+1;$j -lt $streams.Count;$j++){
  $left=$streams[$i];$right=$streams[$j]
  if($null -eq $left.actual_send_observed_utc_ms -or $null -eq $right.actual_send_observed_utc_ms -or $null -eq $left.terminal_observed_utc_ms -or $null -eq $right.terminal_observed_utc_ms){continue}
  $begin=[Math]::Max($left.actual_send_observed_utc_ms,$right.actual_send_observed_utc_ms);$end=[Math]::Min($left.terminal_observed_utc_ms,$right.terminal_observed_utc_ms)
  if($end -gt $begin){$overlaps.Add(@{left_call=$left.call_id;right_call=$right.call_id;start_utc_ms=$begin;end_utc_ms=$end;overlap_ms=$end-$begin})}
}}
$silence=[Collections.Generic.List[object]]::new()
for($i=1;$i -lt $ordered.Count;$i++){
  $gap=[double]$ordered[$i].callback_utc_ms-[double]$ordered[$i-1].callback_utc_ms
  if($gap -ge 5000){$silence.Add(@{from_utc_ms=$ordered[$i-1].callback_utc_ms;to_utc_ms=$ordered[$i].callback_utc_ms;gap_ms=$gap;interpretation='No persisted callback in this interval; provider/local work may remain active. Not measured thinking or idle time.'})}
}
$summary=@{generated_utc=[DateTime]::UtcNow.ToString('o');trace_path=$tracePath;valid_observations=$rows.Count;invalid_or_partial_lines=$invalid;stage_regions=@($regions);unfinished_regions=@($open.Values);text_requests=@($streams);overlapping_requests=@($overlaps);callback_silence_windows=@($silence);poll_observation_files_separate='course-N-queue-samples.jsonl';limitations=@('Trace follows fenced callbacks; region elapsed includes orchestration and persistence-entry delay.','Alignment may combine CTC and configured Silero; no split inference times.','Nonstream waiting does not expose thinking.','First bytes are first persisted byte-count observation; not the GUI poll time.')}
[IO.File]::WriteAllText((Join-Path $ControlRoot 'timing-summary.json'),($summary|ConvertTo-Json -Depth 90),(New-Object Text.UTF8Encoding($false)))
$summary|ConvertTo-Json -Depth 90
