# Samples the rustc and linker processes of ONE cargo target dir while a build runs (Windows):
# peak working set of those processes together, and how long each linker ran.
# Used by src/scripts/build-speed/measure.sh; stops when -StopFile appears. Other builds on the
# machine are ignored: a rustc counts only when its command line names the target dir, a
# linker only when its parent is one of those rustc processes.
param(
  [Parameter(Mandatory)] [string] $TargetDir,
  [Parameter(Mandatory)] [string] $OutFile,
  [Parameter(Mandatory)] [string] $StopFile,
  [double] $IntervalSec = 0.5
)
$leaf = [regex]::Escape((Split-Path $TargetDir -Leaf)) + '[\\/]'
$mine = @{}      # rustc pid -> $true
$links = @{}     # linker pid -> @(first, last) seconds
$peak = 0.0
$sw = [Diagnostics.Stopwatch]::StartNew()
while (-not (Test-Path $StopFile)) {
  $now = $sw.Elapsed.TotalSeconds
  $procs = Get-CimInstance Win32_Process -Filter "Name='rustc.exe' OR Name='link.exe' OR Name='rust-lld.exe' OR Name='lld-link.exe'" -ErrorAction SilentlyContinue
  $ws = 0.0
  foreach ($p in $procs) {
    if ($p.Name -eq 'rustc.exe') {
      if (-not $mine.ContainsKey($p.ProcessId)) { if ($p.CommandLine -match $leaf) { $mine[$p.ProcessId] = $true } }
      if ($mine.ContainsKey($p.ProcessId)) { $ws += $p.WorkingSetSize }
    } elseif ($mine.ContainsKey($p.ParentProcessId)) {
      $ws += $p.WorkingSetSize
      if ($links.ContainsKey($p.ProcessId)) { $links[$p.ProcessId][1] = $now } else { $links[$p.ProcessId] = @($now, $now) }
    }
  }
  if ($ws -gt $peak) { $peak = $ws }
  Start-Sleep -Milliseconds ([int]($IntervalSec * 1000))
}
$linkSum = 0.0
foreach ($v in $links.Values) { $linkSum += ($v[1] - $v[0]) + $IntervalSec }
"peak_rss_gb={0:N2} linker_runs={1} linker_seconds_sum={2:N1} sampled_seconds={3:N0}" -f ($peak / 1GB), $links.Count, $linkSum, $sw.Elapsed.TotalSeconds |
  Out-File -FilePath $OutFile -Encoding utf8
