# Warm incremental Rust builds. Run in a clean worktree with an idle shared cache.
param(
    [ValidateSet('dev','iterate')][string]$Profile = 'iterate',
    [ValidatePattern('^space3d-[a-z0-9-]+$')][string]$Package = 'space3d-render',
    [ValidateRange(1,100)][int]$Runs = 3
)
$ErrorActionPreference = 'Stop'
if (-not (Test-Path "src/crates/$Package/src/lib.rs")) { throw "Run from the workspace root with a library package name" }
$source = Get-Item "src/crates/$Package/src/lib.rs"
$build = @('build', '--locked', '--profile', $Profile, '-p', $Package)
& cargo @build
if ($LASTEXITCODE) { throw 'Warmup failed' }
foreach ($iteration in 1..$Runs) {
    # Invalidate this crate without changing the source or clearing any cache.
    $source.LastWriteTimeUtc = [DateTime]::UtcNow
    $watch = [Diagnostics.Stopwatch]::StartNew()
    & cargo @build
    if ($LASTEXITCODE) { throw 'Build failed' }
    $watch.Stop()
    [pscustomobject]@{ Package=$Package; Profile=$Profile; Run=$iteration; Milliseconds=$watch.ElapsedMilliseconds }
}
