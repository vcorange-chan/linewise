param(
  [ValidateSet('Prepare','Launch','Course','Snapshot','Navigate','Query','Timing','Persist')][string]$Action = 'Prepare',
  [ValidateRange(1,3)][int]$Course = 1,
  [string]$ControlRoot = 'D:/Projects/Linewise-artifacts/validation/three-course-20261026-01',
  [string]$App = 'D:/Apps/Linewise/linewise_app.exe',
  [string]$ExpectedAppSha256,
  [string]$WhisperModel,
  [string]$CtcModel = 'D:/Projects/Linewise-integration-20261020/target/ctc-export-20261022-01/english-ls960.onnx',
  [string]$SileroModel = 'D:/Projects/Linewise-integration-20261020/target/silero-native-model-20261024-01/silero_vad.onnx',
  [ValidateRange(1,360)][int]$MaximumMinutes = 180,
  [string]$Page = 'progress',
  [ValidateSet('queue_get','course','export','events_since')][string]$QueryAction = 'queue_get',
  [string]$QueryParams = '{}',
  [switch]$RunReal
)
# Development acceptance driver. The installed GUI remains the sole SQLite
# writer and calls the same controller import as the visible button. No Python,
# service discovery, API preflight, automatic retry or headless engine.
$ErrorActionPreference = 'Stop'
$Utf8 = New-Object Text.UTF8Encoding($false)
$ControlRoot = [IO.Path]::GetFullPath($ControlRoot)
$approvedBase = [IO.Path]::GetFullPath('D:/Projects/Linewise-artifacts/validation/')
if (-not $ControlRoot.StartsWith($approvedBase,[StringComparison]::OrdinalIgnoreCase)) { throw 'Control root must be a private D-drive validation directory' }
$workspace = Join-Path $ControlRoot 'workspace'
function Save([string]$name,$value) {
  [IO.File]::WriteAllText((Join-Path $ControlRoot $name), ($value | ConvertTo-Json -Depth 90), $Utf8)
}
function Read([string]$name) { Get-Content -LiteralPath (Join-Path $ControlRoot $name) -Raw | ConvertFrom-Json }
function FileFact([string]$path) {
  $item = Get-Item -LiteralPath $path
  if ($item.PSIsContainer -or $item.Length -le 0) { throw 'Required input is not a nonempty file' }
  return @{path=$item.FullName;bytes=$item.Length;sha256=(Get-FileHash -LiteralPath $item.FullName -Algorithm SHA256).Hash.ToLowerInvariant()}
}
function Invoke-Agent([string]$name,$parameters,[int]$timeoutSeconds=180) {
  $identity = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds().ToString() + '-' + [Guid]::NewGuid().ToString('N')
  $file = "$identity.json"
  $staged = Join-Path $ControlRoot "$identity.tmp"
  [IO.File]::WriteAllText($staged,(@{action=$name;params=$parameters}|ConvertTo-Json -Compress -Depth 70),$Utf8)
  Move-Item -LiteralPath $staged -Destination (Join-Path $ControlRoot "requests/$file")
  $response = Join-Path $ControlRoot "responses/$file"
  $deadline = [DateTime]::UtcNow.AddSeconds($timeoutSeconds)
  while (-not (Test-Path -LiteralPath $response)) {
    if ([DateTime]::UtcNow -gt $deadline) { throw "GUI response timeout; preserve $file and claimed outcome; never resend automatically" }
    Start-Sleep -Milliseconds 500
  }
  $reply = Get-Content -LiteralPath $response -Raw | ConvertFrom-Json
  if (-not $reply.ok) { throw "GUI action failed; inspect response $file and shared outbox/queue; do not resend" }
  return $reply.result
}
function Assert-Quiescent($snapshot) {
  if (-not $snapshot.ready -or $snapshot.busy -or $snapshot.closing -or -not $snapshot.service_settings_loaded -or $snapshot.service_settings_loading) { throw 'GUI is not ready for a new course/configuration' }
  if (@($snapshot.jobs | Where-Object { $_.state -notin @('completed','cancelled') }).Count) { throw 'An earlier job is unsettled; inspect it before proceeding' }
}
function SettingsFor([int]$number) { Read "course-$number-settings.json" }
if ($Action -eq 'Prepare') {
  if (Test-Path -LiteralPath $ControlRoot) { throw 'Control root already exists; preparation never overwrites an existing run' }
  if (-not $WhisperModel) {
    $formal = Get-Content -LiteralPath 'C:/Users/1/AppData/Roaming/dev.linewise/Linewise/workspace/settings.json' -Raw | ConvertFrom-Json
    $WhisperModel = $formal.preferences.local_whisper_model_path
  }
  $sourcePaths = @(
    'C:/Users/1/Downloads/0910[MATH2302_S2_2026_ST-s1-low.mp4',
    'C:/Users/1/Downloads/AstroTutorial.mp4',
    'C:/Users/1/Downloads/ComputerArchitectureLecture1.mp4'
  )
  $sizes = @(33577915,234202158,265145030)
  $sources = @()
  for ($i=0; $i -lt 3; $i++) {
    $fact = FileFact $sourcePaths[$i]
    if ($fact.bytes -ne $sizes[$i]) { throw "Source byte length differs for course $($i+1)" }
    $sources += $fact
  }
  $models = @((FileFact $WhisperModel),(FileFact $CtcModel),(FileFact $SileroModel))
  [void][IO.Directory]::CreateDirectory($workspace)
  foreach ($folder in @('requests','responses','claimed')) { [void][IO.Directory]::CreateDirectory((Join-Path $ControlRoot $folder)) }
  Save 'prepared-inputs.json' @{
    schema_version=1;prepared_utc=[DateTime]::UtcNow.ToString('o');sources=$sourcePaths;source_facts=$sources;model_facts=$models;
    workspace=$workspace;scope='Installed visible Windows App; three fresh sequential courses in one private workspace';
    api_probe_requested=$false;model_inference_started=$false;credentials_persisted=$false;old_course_reused=$false
  }
  for ($number=1; $number -le 3; $number++) {
    $primary = switch ($number) {
      1 { @{id='acceptance-primary';endpoint='https://api.anthropic.com/v1/chat/completions';model='claude-haiku-5-5';credential_ref='ANTHROPIC_API_KEY';timeout_ms=900000;max_concurrency=2;request_options=@{dialect='prompt_json'}} }
      2 { @{id='acceptance-primary';endpoint='https://api.moonshot.cn/v1/chat/completions';model='kimi-k2.6';credential_ref='Kimi_API_KEY';timeout_ms=900000;max_concurrency=2} }
      3 { @{id='acceptance-primary';endpoint='https://ark.cn-beijing.volces.com/api/v3/chat/completions';model='ep-20261026003511-grccj';credential_ref='VOLCENGINE_ARK_API_KEY';timeout_ms=900000;max_concurrency=2} }
    }
    $review = @{id='acceptance-independent';endpoint='https://api.deepseek.com/chat/completions';model='deepseek-flash';credential_ref='DEEPSEEK_API_KEY';timeout_ms=900000;max_concurrency=2;request_options=@{dialect='deepseek';thinking='enabled'}}
    $speechProfiles = @()
    $fileRoute = @{kind='local_whisper'}
    if ($number -gt 1) {
      $provider = if ($number -eq 2) { 'doubao_file' } else { 'elevenlabs' }
      $model = if ($number -eq 2) { 'bigmodel' } else { 'scribe_v2' }
      $reference = if ($number -eq 2) { 'VOLCENGINE_SPEECH_API_KEY' } else { 'ELEVENLABS_API_KEY' }
      $speechProfiles = @(@{id='acceptance-file-asr';provider_id=$provider;model=$model;credential_refs=@{api_key=$reference};options=@{}})
      $fileRoute = @{kind='cloud';profile_id='acceptance-file-asr'}
    }
    $services = @{
      profiles=@($primary,$review);routes=@{text_processing='acceptance-primary';verify_equivalence='acceptance-independent'};
      speech=@{schema_version=1;profiles=$speechProfiles;routes=@{file_asr=$fileRoute;dictation_asr=@{kind='disabled'}}}
    }
    $settings = @{services=$services;preferences=@{
      windows_gpu_offline_v1=($number -eq 1);windows_local_text_services_v1=$true;
      local_whisper_model_path=$WhisperModel;local_alignment_model_path=$CtcModel;local_acoustic_model_path=$SileroModel;
    }}
    Save "course-$number-settings.json" $settings
  }
  Save 'workspace/settings.json' (SettingsFor 1)
  Save 'preparation-result.json' @{status='prepared_no_real_work';source_count=3;source_order=$sourcePaths;workspace=$workspace;configuration_keys_only=$true;api_calls=0;models_run=0}
  Write-Output 'Prepared three sequential fresh GUI courses. No App, API or model was started.'
  exit 0
}
if (-not (Test-Path -LiteralPath (Join-Path $ControlRoot 'prepared-inputs.json'))) { throw 'Prepare the fresh run first' }
if ($Action -eq 'Launch') {
  if (-not $RunReal) { throw 'Launch requires explicit -RunReal for the approved acceptance session' }
  if (-not $ExpectedAppSha256) { throw 'The installed App hash must be supplied before launch' }
  $fact=FileFact $App
  if ($fact.sha256 -cne $ExpectedAppSha256.ToLowerInvariant()) { throw 'Installed App hash differs' }
  if (Test-Path -LiteralPath (Join-Path $ControlRoot 'bridge-ready.json')) {
    $prior=Read 'bridge-ready.json'
    if (Get-Process -Id $prior.pid -ErrorAction SilentlyContinue) { throw 'An existing GUI control process is still alive; do not open another engine' }
  }
  $keys=@{}
  $allowed=@('ANTHROPIC_API_KEY','DEEPSEEK_API_KEY','Kimi_API_KEY','ELEVENLABS_API_KEY','VOLCENGINE_ARK_API_KEY','VOLCENGINE_SPEECH_API_KEY')
  foreach ($line in [IO.File]::ReadAllLines('C:/Users/1/Documents/OMP/api-keys.env')) {
    if ($line -match '^\s*(?:export\s+)?([A-Za-z_][A-Za-z_0-9]*)\s*=\s*(.*)$' -and $Matches[1] -cin $allowed) {
      $name=$Matches[1];$value=$Matches[2].Trim()
      if ($value.Length -ge 2 -and (($value.StartsWith('"') -and $value.EndsWith('"')) -or ($value.StartsWith("'") -and $value.EndsWith("'")))) { $value=$value.Substring(1,$value.Length-2) }
      $keys[$name]=$value
    }
  }
  foreach ($name in $allowed) { if (-not $keys[$name]) { throw "Missing credential reference: $name" } }
  $info=New-Object Diagnostics.ProcessStartInfo
  $info.FileName=$fact.path;$info.WorkingDirectory=[IO.Path]::GetDirectoryName($fact.path)
  $info.UseShellExecute=$false;$info.CreateNoWindow=$false
  $info.Arguments='--agent-control-dir="'+$ControlRoot+'" --agent-workspace-root="'+$workspace+'"'
  foreach ($name in $keys.Keys) { $info.EnvironmentVariables[$name]=$keys[$name] }
  $info.EnvironmentVariables['LINEWISE_STAGE_TRACE_PATH'] = Join-Path $ControlRoot 'stage-trace.jsonl'
  $actor=[Diagnostics.Process]::Start($info)
  Save 'gui-launch.json' @{pid=$actor.Id;started_utc=[DateTime]::UtcNow.ToString('o');app=$fact;workspace=$workspace;credentials_in_process_environment_only=$true;network_listener=$false;stage_trace_path=(Join-Path $ControlRoot 'stage-trace.jsonl')}
  $keys.Clear();$actor.Dispose()
  Write-Output 'Installed GUI launched with the private workspace; no course submitted.'
  exit 0
}
if ($Action -eq 'Timing') { & (Join-Path $PSScriptRoot 'summarize-stage-trace.ps1') -ControlRoot $ControlRoot; exit 0 }
if ($Action -eq 'Persist') {
  if (-not $RunReal) { throw 'Persist requires explicit -RunReal; normal settings-save availability checks will run' }
  $receipt=Join-Path $ControlRoot 'persist-settings-requested.json'
  if(Test-Path -LiteralPath $receipt){throw 'Final settings persistence was already requested; inspect the original response before deciding a retry'}
  Save 'persist-settings-requested.json' @{requested_utc=[DateTime]::UtcNow.ToString('o');normal_save_checks_requested=$true}
  $result=Invoke-Agent 'persist_current_settings' @{} 900
  Save 'persist-settings-result.json' $result
  $result|ConvertTo-Json -Depth 90
  exit 0
}
if ($Action -eq 'Snapshot') { Invoke-Agent 'snapshot' @{} | ConvertTo-Json -Depth 90; exit 0 }
if ($Action -eq 'Navigate') { Invoke-Agent 'navigate' @{page=$Page} | ConvertTo-Json -Depth 90; exit 0 }
if ($Action -eq 'Query') { Invoke-Agent $QueryAction ($QueryParams | ConvertFrom-Json -AsHashtable) | ConvertTo-Json -Depth 90; exit 0 }
if (-not $RunReal) { throw 'Course submission requires explicit -RunReal' }
if (Test-Path -LiteralPath (Join-Path $ControlRoot "course-$Course-submission.json")) { throw 'This course already has a saved submission; inspect/resume its original queue task instead of resending' }
if ($Course -gt 1) {
  $previous=Read "course-$($Course-1)-result.json"
  if ($previous.status -ne 'completed') { throw 'The preceding course is not confirmed completed' }
}
$snapshot=Invoke-Agent 'snapshot' @{}
Assert-Quiescent $snapshot
$settings=SettingsFor $Course
Save 'workspace/settings.json' $settings
$reloaded=Invoke-Agent 'reload_configuration' @{}
Assert-Quiescent $reloaded
$prepared=Read 'prepared-inputs.json'
$source=$prepared.sources[$Course-1]
$before=FileFact $source
if ($before.sha256 -cne $prepared.source_facts[$Course-1].sha256) { throw 'Source changed since preparation' }
$summary=@{status='dispatch_started_outcome_not_yet_confirmed';course=$Course;source=$before;started_utc=[DateTime]::UtcNow.ToString('o');settings_sha256=(Get-FileHash -LiteralPath (Join-Path $ControlRoot "course-$Course-settings.json") -Algorithm SHA256).Hash.ToLowerInvariant();no_automatic_retry=$true}
Save "course-$Course-submission.json" $summary
try {
  $admission=Invoke-Agent 'import_audio' @{source_path=$source;language='en';target_language='zh';display_name="Acceptance $Course - $([IO.Path]::GetFileNameWithoutExtension($source))"} 300
  $summary.request_id=$admission.request_id
  Save "course-$Course-submission.json" $summary
  $deadline=[DateTime]::UtcNow.AddMinutes($MaximumMinutes)
  $last='';$lastProgressAt=[DateTime]::UtcNow
  while ($true) {
    $job=Invoke-Agent 'queue_get' @{request_id=$summary.request_id}
    $now=[DateTime]::UtcNow
    $encoded=$job|ConvertTo-Json -Compress -Depth 80
    if ($encoded -ne $last) {
      $last=$encoded;$lastProgressAt=$now
      [IO.File]::AppendAllText((Join-Path $ControlRoot "course-$Course-queue-samples.jsonl"),(@{observed_utc=$now.ToString('o');job=$job}|ConvertTo-Json -Compress -Depth 85)+"`n",$Utf8)
      Write-Output ("{0} course={1} state={2} stage={3} generation={4} revision={5}" -f $now.ToString('o'),$Course,$job.state,$job.stage,$job.generation,$job.revision)
    }
    Save "course-$Course-latest.json" @{sampled_utc=$now.ToString('o');last_observed_change_utc=$lastProgressAt.ToString('o');unchanged_seconds=($now-$lastProgressAt).TotalSeconds;job=$job;interpretation='Unchanged projection is not proof of ongoing model work or thinking.'}
    if ($job.state -eq 'completed') { $summary.status='completed';$summary.job=$job;break }
    if ($job.state -in @('needs_manual','awaiting_retry','interrupted','cancelled')) { $summary.status='stopped_for_diagnosis';$summary.job=$job;break }
    if ($now -gt $deadline) { $summary.status='observation_bound_reached_task_not_cancelled';$summary.job=$job;break }
    Start-Sleep -Seconds 2
  }
} catch { $summary.status='driver_failed_preserve_claim_and_task';$summary.error=$_.Exception.Message }
$summary.ended_utc=[DateTime]::UtcNow.ToString('o')
Save "course-$Course-result.json" $summary
Write-Output ($summary|ConvertTo-Json -Depth 90)
if ($summary.status -ne 'completed') { exit 1 }
