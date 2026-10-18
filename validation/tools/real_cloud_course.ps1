param(
  [Parameter(Mandatory=$true)][string]$Headless,
  [Parameter(Mandatory=$true)][string]$ExpectedSha256,
  [Parameter(Mandatory=$true)][string]$RunDirectory,
  [switch]$RunReal
)
# Acceptance driver only. No discovery, automatic retry, old database mutation,
# or secret value in configuration/logs. Legacy RPC awaits the shared worker,
# including its failure/exit notification, rather than polling stale progress.
$ErrorActionPreference = 'Stop'
$Repo = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$Audio = Join-Path $Repo 'target/android-real-api-short-media-20261018-01/OMP-course-short.wav'
$Utf8 = New-Object System.Text.UTF8Encoding($false)
if (-not $RunReal) { Write-Output 'Prepared only; use -RunReal to make one new short-course request.'; exit 0 }
$Headless = (Resolve-Path -LiteralPath $Headless).Path
if ((Get-FileHash -LiteralPath $Headless -Algorithm SHA256).Hash.ToLowerInvariant() -ne $ExpectedSha256.ToLowerInvariant()) { throw 'Headless provenance differs' }
if (Test-Path -LiteralPath $RunDirectory) { throw 'Run directory already exists; never repeat a dispatch implicitly' }
$RunDirectory = [IO.Path]::GetFullPath($RunDirectory)
$ownedRoot=[IO.Path]::GetFullPath((Join-Path $Repo 'target'))+[IO.Path]::DirectorySeparatorChar
if (-not $RunDirectory.StartsWith($ownedRoot,[StringComparison]::OrdinalIgnoreCase)) { throw 'Acceptance run must be inside this repository target directory' }
[void][IO.Directory]::CreateDirectory($RunDirectory)
$Keys = @{}
foreach ($line in [IO.File]::ReadAllLines('C:/Users/1/Documents/OMP/api-keys.env')) {
  if ($line -match '^\s*(?:export\s+)?(DEEPSEEK_API_KEY|ELEVENLABS_API_KEY)\s*=\s*(.*)$') {
    $value = $Matches[2].Trim()
    if ($value.Length -ge 2 -and (($value.StartsWith('"') -and $value.EndsWith('"')) -or ($value.StartsWith("'") -and $value.EndsWith("'")))) { $value = $value.Substring(1,$value.Length-2) }
    $Keys[$Matches[1]] = $value
  }
}
foreach ($name in @('DEEPSEEK_API_KEY','ELEVENLABS_API_KEY')) { if (-not $Keys[$name]) { throw "Missing credential reference: $name" } }
function Safe([string]$text) { foreach ($secret in $Keys.Values) { $text = $text.Replace($secret,'[REDACTED]') }; return $text }
function Save([string]$name,$value) { [IO.File]::WriteAllText((Join-Path $RunDirectory $name),(Safe ($value | ConvertTo-Json -Depth 80)),$Utf8) }
function New-V7 { $stamp=[DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds().ToString('x12'); $random=[Guid]::NewGuid().ToString('N'); return "$($stamp.Substring(0,8))-$($stamp.Substring(8,4))-7$($random.Substring(0,3))-8$($random.Substring(3,3))-$($random.Substring(6,12))" }
function Start-Actor([string]$phase) {
  $info = New-Object Diagnostics.ProcessStartInfo
  $info.FileName=$Headless
  $info.Arguments='--db "'+(Join-Path $RunDirectory 'course.sqlite')+'" --config "'+(Join-Path $RunDirectory 'services.json')+'"'
  $info.WorkingDirectory=$Repo; $info.UseShellExecute=$false; $info.CreateNoWindow=$true
  $info.RedirectStandardInput=$true; $info.RedirectStandardOutput=$true; $info.RedirectStandardError=$true
  $info.StandardInputEncoding=$Utf8; $info.StandardOutputEncoding=$Utf8; $info.StandardErrorEncoding=$Utf8
  foreach ($name in $Keys.Keys) { $info.EnvironmentVariables[$name]=$Keys[$name] }
  $script:Actor=New-Object Diagnostics.Process
  $Actor.StartInfo=$info
  [void]$Actor.Start()
  $script:Errors=$Actor.StandardError.ReadToEndAsync()
  $script:Sequence=0; $script:Phase=$phase; $script:PendingLine=$null
  Save "$Phase-actor.json" @{pid=$Actor.Id;start_utc=$Actor.StartTime.ToUniversalTime().ToString('o');binary=$Headless;sha256=$ExpectedSha256}
}
function Rpc([string]$method,$parameters) {
  $script:Sequence++
  Write-Host ("RPC {0} {1}" -f $Phase,$method)
  $wire=@{jsonrpc='2.0';id=$Sequence;method=$method;params=$parameters}|ConvertTo-Json -Compress -Depth 80
  [IO.File]::AppendAllText((Join-Path $RunDirectory "$Phase-requests.jsonl"),(Safe $wire)+"`n",$Utf8)
  $Actor.StandardInput.WriteLine($wire); $Actor.StandardInput.Flush()
  $script:PendingLine=$Actor.StandardOutput.ReadLineAsync()
  if (-not $PendingLine.Wait(900000)) { throw "RPC exceeded 15 minute bound: $method; outcome unknown, do not resend" }
  $line=$PendingLine.GetAwaiter().GetResult(); $script:PendingLine=$null
  if ($null -eq $line) { throw 'Headless exited before RPC response; do not resend unknown request' }
  [IO.File]::AppendAllText((Join-Path $RunDirectory "$Phase-responses.jsonl"),(Safe $line)+"`n",$Utf8)
  $reply=$line|ConvertFrom-Json
  if ($reply.id -ne $Sequence) { throw 'RPC response identity differs' }
  if ($reply.error) { throw (Safe ($reply.error|ConvertTo-Json -Compress -Depth 15)) }
  return $reply.result
}
function Close-Actor {
  if (-not $script:Actor) { return }
  $receipt=@{pid=$Actor.Id;forced_termination=$false;stdin_close_error=$null;reader_joined=$false}
  try { $Actor.StandardInput.Close() } catch { $receipt.stdin_close_error=Safe $_.Exception.Message }
  try {
    if (-not $Actor.WaitForExit(240000)) {
      # The held Process is this driver's child, never a discovered PID/name.
      $receipt.forced_termination=$true
      $Actor.Kill()
      if (-not $Actor.WaitForExit(30000)) { throw 'Owned headless did not exit after termination' }
    }
    $receipt.actual_exit_code=$Actor.ExitCode
    $tail=''
    if ($script:PendingLine) {
      if (-not $PendingLine.Wait(10000)) { throw 'Pending stdout reader did not exit' }
      $tail=[string]$PendingLine.GetAwaiter().GetResult()
    }
    $tail += $Actor.StandardOutput.ReadToEnd()
    if (-not $Errors.Wait(10000)) { throw 'Stderr reader did not exit' }
    [IO.File]::WriteAllText((Join-Path $RunDirectory "$Phase-stderr.log"),(Safe $Errors.GetAwaiter().GetResult()),$Utf8)
    [IO.File]::WriteAllText((Join-Path $RunDirectory "$Phase-tail.log"),(Safe $tail),$Utf8)
    $receipt.reader_joined=$true
  } finally { Save "$Phase-exit.json" $receipt; $Actor.Dispose(); $script:Actor=$null }
  if ($receipt.forced_termination -or $receipt.actual_exit_code -ne 0 -or -not $receipt.reader_joined) { throw 'Headless shutdown was not a clean success; preserve evidence, do not retry' }
}
$Summary=@{started_utc=[DateTime]::UtcNow.ToString('o');status='started';headless_sha256=$ExpectedSha256;source_sha256=(Get-FileHash -LiteralPath $Audio -Algorithm SHA256).Hash.ToLowerInvariant();no_vendor_probe=$true;no_automatic_retry=$true;scope='headless real services, not GUI acceptance'}
$exitCode=1
try {
  $config=@{profiles=@(@{id='text-main';endpoint='https://api.deepseek.com/chat/completions';model='deepseek-flash';credential_ref='DEEPSEEK_API_KEY';timeout_ms=180000},@{id='text-independent';endpoint='https://api.deepseek.com/chat/completions';model='deepseek-v4-pro';credential_ref='DEEPSEEK_API_KEY';timeout_ms=180000});routes=@{group_fragments='text-main';rewrite_sentence='text-main';translate='text-main';verify_equivalence='text-independent'};speech=@{schema_version=1;profiles=@(@{id='file-asr';provider_id='elevenlabs';model='scribe_v2';credential_refs=@{api_key='ELEVENLABS_API_KEY'};options=@{}});routes=@{file_asr=@{kind='cloud';profile_id='file-asr'};dictation_asr=@{kind='disabled'}}}}
  Save 'services.json' $config
  $importId=New-V7; $prepareId=New-V7; $mediaId=New-V7
  Save 'task-identities-before-send.json' @{import_request_id=$importId;prepare_request_id=$prepareId;media_request_id=$mediaId;allocated_utc=[DateTime]::UtcNow.ToString('o');new_database=$true;old_failed_database_untouched=$true}
  $unused=Join-Path $RunDirectory 'unused-local-model'
  $import=@{request=@{idempotency_key=$importId;pcm_path=$Audio;language='en'};config=@{executable=$unused;ffmpeg='C:/Users/1/AppData/Local/Programs/ffmpeg/bin/ffmpeg.exe';ffprobe_path='C:/Users/1/AppData/Local/Programs/ffmpeg/bin/ffprobe.exe';model_dir=$unused;model='small';job_root=(Join-Path $RunDirectory 'jobs')}}
  Start-Actor 'course'
  $importResult=Rpc 'process_audio' $import
  Save 'import-result.json' $importResult
  $materialId=$importResult.material_id
  if (-not $materialId) { throw 'Completed import has no material identity' }
  $prepare=@{request_id=$prepareId;material_id=$materialId;target_language='zh'}
  Save 'prepare-result.json' (Rpc 'prepare_course' $prepare)
  Save 'import-terminal.json' (Rpc 'workspace_command' @{queue_get=@{request_id=$importId}})
  Save 'prepare-terminal.json' (Rpc 'workspace_command' @{queue_get=@{request_id=$prepareId}})
  Save 'media-result.json' (Rpc 'attach_audio' @{request_id=$mediaId;material_id=$materialId;source_path=$Audio;workspace_dir=(Join-Path $RunDirectory 'media')})
  $export=Rpc 'workspace_command' @{export=@{material_id=$materialId}}
  Save 'course-export.json' $export
  if (-not $export.sentences.Count -or @($export.sentences|Where-Object { -not $_.translation }).Count) { throw 'Prepared export has missing sentences/translations' }
  Close-Actor
  $Summary.material_id=$materialId; $Summary.sentence_count=$export.sentences.Count
  $python='C:/Users/1/.cache/codex-runtimes/codex-primary-runtime/dependencies/python/python.exe'
  & $python (Join-Path $PSScriptRoot 'real_cloud_course_audit.py') (Join-Path $RunDirectory 'course.sqlite') (Join-Path $RunDirectory 'audit-before-replay.json')
  if ($LASTEXITCODE -ne 0) { throw 'Closed database audit failed' }
  Start-Actor 'replay'
  Save 'import-replay.json' (Rpc 'process_audio' $import)
  Save 'prepare-replay.json' (Rpc 'prepare_course' $prepare)
  Save 'course-export-reopened.json' (Rpc 'workspace_command' @{export=@{material_id=$materialId}})
  Close-Actor
  & $python (Join-Path $PSScriptRoot 'real_cloud_course_audit.py') (Join-Path $RunDirectory 'course.sqlite') (Join-Path $RunDirectory 'audit-after-replay.json')
  if ($LASTEXITCODE -ne 0) { throw 'Reopened database audit failed' }
  $before=Get-Content -LiteralPath (Join-Path $RunDirectory 'audit-before-replay.json') -Raw|ConvertFrom-Json
  $after=Get-Content -LiteralPath (Join-Path $RunDirectory 'audit-after-replay.json') -Raw|ConvertFrom-Json
  if ($before.business_digest -ne $after.business_digest) { throw 'Replay changed raw/dispatch/cache/course business content' }
  if ((Get-Content -LiteralPath (Join-Path $RunDirectory 'course-export.json') -Raw) -ne (Get-Content -LiteralPath (Join-Path $RunDirectory 'course-export-reopened.json') -Raw)) { throw 'Reopened course projection differs' }
  $Summary.status='passed_real_cloud_course_and_same_uuid_replay'; $Summary.replay_business_unchanged=$true; $exitCode=0
} catch { $Summary.status='failed_preserved_no_automatic_retry'; $Summary.error=Safe $_.Exception.Message }
finally {
  try { Close-Actor } catch { $Summary.shutdown_error=Safe $_.Exception.Message; $exitCode=1 }
  $Summary.source_sha256_after=(Get-FileHash -LiteralPath $Audio -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($Summary.source_sha256_after -ne $Summary.source_sha256) { $Summary.source_changed=$true; $Summary.status='failed_preserved_source_changed'; $exitCode=1 }
  $Summary.ended_utc=[DateTime]::UtcNow.ToString('o')
  Save 'result.json' $Summary
  Write-Output ($Summary|ConvertTo-Json -Compress -Depth 10)
  $Keys.Clear()
}
exit $exitCode
