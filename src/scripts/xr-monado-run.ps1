# Run an OpenXR app against Monado's simulated headset, headless (null compositor: no window, no
# focus taken), then shut the service down. See src/docs/xr.md, "Testing against Monado".
#
#   pwsh src/scripts/xr-monado-run.ps1 -Exe <path to xr_hello.exe> [-Frames 300] [-Monado E:/cache/xr/monado/build]
#     [-Loader E:/cache/xr/loader/openxr_loader.dll]
param(
  [Parameter(Mandatory = $true)][string]$Exe,
  [int]$Frames = 300,
  [string]$Monado = 'E:/cache/xr/monado/build',
  [string]$Loader = 'E:/cache/xr/loader/openxr_loader.dll',
  [string]$Out = 'target/xr_hello'
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $Out | Out-Null
$env:XRT_COMPOSITOR_NULL = '1'
$env:XRT_LOG = 'info'
$env:SIMULATED_LEFT = 'simple'
$env:SIMULATED_RIGHT = 'simple'
$svc = Start-Process -FilePath "$Monado/src/xrt/targets/service/monado-service.exe" -PassThru -WindowStyle Hidden `
  -RedirectStandardOutput "$Out/monado-service.out" -RedirectStandardError "$Out/monado-service.err"
try {
  Start-Sleep 4
  $env:XR_RUNTIME_JSON = (Resolve-Path "$Monado/openxr_monado-dev.json").Path
  $env:SPACE3D_OPENXR_LOADER = $Loader
  $env:SPACE3D_EXIT_AFTER_FRAMES = "$Frames"
  $env:SPACE3D_XR_OUT = $Out
  & $Exe 2>&1 | Tee-Object -FilePath "$Out/openxr-run.log"
  "exit code $LASTEXITCODE"
} finally {
  Stop-Process -Id $svc.Id -Force -ErrorAction SilentlyContinue
}
