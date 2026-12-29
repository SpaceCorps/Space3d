#Requires -Version 7.0
# Time real edits in independent copies. Exclude setup, source writes and play.
param(
    [ValidateRange(1, 50)][int] $Count = 10,
    [ValidateRange(1, 4)][int] $Workers = 1
)
$ErrorActionPreference = 'Stop'
$root = Join-Path $PSScriptRoot 'out'
& "$PSScriptRoot/build.ps1" -Test
$work = Join-Path $root ("bench-" + [guid]::NewGuid().ToString('N'))
$barrier = [Threading.Barrier]::new($Workers)
try {
    $source = [IO.File]::ReadAllText("$PSScriptRoot/game.rs")
    if (!$source.Contains('const SPEED: f32 = 3.0;')) { throw 'Use the original sample speed for this benchmark.' }
    foreach ($worker in 1..$Workers) {
        [void][IO.Directory]::CreateDirectory("$work/$worker/out")
        foreach ($name in 'build.ps1','game.rs','scene.ron','player.rs','out/wire.rs','out/space3d_dotnet_native.dll') {
            Copy-Item -LiteralPath "$PSScriptRoot/$name" -Destination "$work/$worker/$name"
        }
    }

    $samples = @(1..$Workers | ForEach-Object -ThrottleLimit $Workers -Parallel {
        $ErrorActionPreference = 'Stop'
        $worker = $_
        $dir = "$using:work/$worker"
        $source = $using:source
        $barrier = $using:barrier
        & "$dir/build.ps1" -Test | Out-Null
        $frozen = foreach ($name in 'libplayer.rlib','space3d_dotnet_native.dll') {
            Get-Item -LiteralPath "$dir/out/$name" | Select-Object FullName, LastWriteTimeUtc
        }
        foreach ($i in 1..$using:Count) {
            $speed = (3.0 + $i / 100).ToString('F2', [cultureinfo]::InvariantCulture)
            [IO.File]::WriteAllText("$dir/game.rs", $source.Replace('const SPEED: f32 = 3.0;', "const SPEED: f32 = $speed;"))
            if (!$barrier.SignalAndWait(30000)) { throw 'Timed out waiting for other builds.' }
            $timer = [Diagnostics.Stopwatch]::StartNew()
            & "$dir/build.ps1"
            $timer.Stop()
            $position = & "$dir/out/game.exe" --test
            if ($LASTEXITCODE -or "$position" -notlike "*x=$($speed)00") { throw "Movement check failed for $speed" }
            foreach ($file in $frozen) {
                if ((Get-Item -LiteralPath $file.FullName).LastWriteTimeUtc -ne $file.LastWriteTimeUtc) { throw 'SDK or engine rebuilt' }
            }
            [pscustomobject]@{round=$i; worker=$worker; speed=$speed; milliseconds=[Math]::Round($timer.Elapsed.TotalMilliseconds, 1); check="$position"}
        }
    })
    if ($samples.Count -ne $Count * $Workers) { throw 'Incomplete benchmark.' }
    $samples | Sort-Object round,worker | Export-Csv "$root/timings-$Workers.csv" -NoTypeInformation
    $samples | Sort-Object round,worker | Format-Table
    $times = @($samples.milliseconds | Sort-Object)
    $n = $times.Count
    $median = ($times[[Math]::Floor(($n - 1) / 2)] + $times[[Math]::Floor($n / 2)]) / 2
    Write-Host "Build + link (ms)   min $($times[0])   median $median   max $($times[-1])"
} finally {
    $barrier.Dispose()
    if (Test-Path -LiteralPath $work) {
        # Only the randomly named copy created above, never the developer's game.
        if ((Resolve-Path -LiteralPath $work).Path -ne $work -or (Get-Item $work).LinkType) { throw 'Unexpected benchmark folder' }
        Remove-Item -LiteralPath $work -Recurse -Force
    }
}
