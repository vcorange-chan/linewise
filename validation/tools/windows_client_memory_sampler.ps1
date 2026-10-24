[CmdletBinding()]
param(
  [Parameter(Mandatory)][int]$ObservedProcessId,
  [Parameter(Mandatory)][string]$ExpectedExecutable,
  [Parameter(Mandatory)][string]$OutputDirectory,
  [ValidateRange(1,1800)][int]$MaximumSeconds = 900
)
$ErrorActionPreference = 'Stop'
$expected = (Resolve-Path -LiteralPath $ExpectedExecutable).Path
$output = (Resolve-Path -LiteralPath $OutputDirectory).Path
$process = Get-Process -Id $ObservedProcessId
$actual = $process.MainModule.FileName
if (-not [string]::Equals($expected,$actual,[StringComparison]::OrdinalIgnoreCase)) {
  throw 'Observed executable does not match the explicit expected path'
}
$null = $process.Handle
$identity = @{ pid=$ObservedProcessId; executable=$actual; started_utc=$process.StartTime.ToUniversalTime().ToString('o') }
$stream = [IO.File]::Open((Join-Path $output 'os-memory.jsonl'),[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::Read)
$writer = [IO.StreamWriter]::new($stream,[Text.UTF8Encoding]::new($false))
$writer.AutoFlush = $true
$watch = [Diagnostics.Stopwatch]::StartNew()
$count = 0
$observedPrivateMax = 0L
$observedWorkingMax = 0L
$reportedWorkingPeak = 0L
$exited = $false
$failure = $null
try {
  while ($watch.Elapsed.TotalSeconds -lt $MaximumSeconds) {
    if ($process.HasExited) { $exited=$true; break }
    $process.Refresh()
    if ($process.HasExited) { $exited=$true; break }
    $private = $process.PrivateMemorySize64
    $working = $process.WorkingSet64
    $peak = $process.PeakWorkingSet64
    $row = @{ utc=[DateTime]::UtcNow.ToString('o'); elapsed_seconds=$watch.Elapsed.TotalSeconds;
      private_bytes=$private; working_set_bytes=$working; os_peak_working_set_bytes=$peak;
      cpu_seconds=$process.TotalProcessorTime.TotalSeconds }
    $writer.WriteLine(($row | ConvertTo-Json -Compress))
    $count++
    $observedPrivateMax=[Math]::Max($observedPrivateMax,$private)
    $observedWorkingMax=[Math]::Max($observedWorkingMax,$working)
    $reportedWorkingPeak=[Math]::Max($reportedWorkingPeak,$peak)
    Start-Sleep -Milliseconds 1000
  }
  if (-not $exited) { $exited=$process.HasExited }
} catch {
  if ($process.HasExited) { $exited=$true } else { $failure=$_.Exception.Message }
} finally {
  $writer.Dispose()
  $summary = @{ identity=$identity; samples=$count; elapsed_seconds=$watch.Elapsed.TotalSeconds;
    observed_private_max_bytes=$observedPrivateMax; observed_working_max_bytes=$observedWorkingMax;
    os_reported_peak_working_set_bytes=$reportedWorkingPeak; process_exit_observed=$exited;
    process_exit_code=$(if ($exited) { $process.ExitCode } else { $null }); observation_error=$failure; scope='One explicitly bound process; 1s samples do not establish a private-memory high-water mark' }
  $summary | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $output 'os-memory-summary.json') -Encoding utf8
  $process.Dispose()
}
$summary | ConvertTo-Json -Depth 5
if ($failure) { exit 1 }
if (-not $exited) { exit 2 }
