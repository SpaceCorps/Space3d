# first.ps1 <process id>: puts that process and all below it before the work of others (priority High), again every
# half second until it ends. For measuring on a computer that others keep busy. Only our own processes are touched:
# one that is older than ours has nothing but the old number of its parent in common.
param([int] $root)
$me = Get-Process -Id $PID
$me.PriorityClass = 'High'
while (Get-Process -Id $root -ErrorAction SilentlyContinue) {
  $below = @{}
  foreach ($one in Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Priority, CreationDate) {
    if (-not $below[[int]$one.ParentProcessId]) { $below[[int]$one.ParentProcessId] = @() }
    $below[[int]$one.ParentProcessId] += , $one
  }
  $next = @($root)
  $born = (Get-Process -Id $root -ErrorAction SilentlyContinue).StartTime
  try { (Get-Process -Id $root).PriorityClass = 'High' } catch {}
  $seen = @{}
  while ($next) {
    $these = foreach ($id in $next) { $seen[$id] = $true; $below[$id] }
    $next = @($these | Where-Object { $_ -and -not $seen[[int]$_.ProcessId] -and $_.CreationDate -ge $born } | ForEach-Object {
      if ($_.Priority -lt 13) { try { (Get-Process -Id $_.ProcessId -ErrorAction Stop).PriorityClass = 'High' } catch {} }
      [int]$_.ProcessId
    })
  }
  Start-Sleep -Milliseconds 400
}
