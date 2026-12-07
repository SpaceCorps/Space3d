# Install the prebuilt `space3d` CLI from a GitHub Release (Windows x64 / arm64).
#
#   irm https://raw.githubusercontent.com/SpaceCorps/Space3d/main/install.ps1 | iex
#
# Environment:
#   SPACE3D_VERSION      release tag to install (default: the latest release), e.g. v0.1.1
#   SPACE3D_INSTALL_DIR  where to put space3d.exe (default: %LOCALAPPDATA%\space3d\bin)
#   SPACE3D_REPO         owner/name of the repository (default: SpaceCorps/Space3d)
#   SPACE3D_NO_MODIFY_PATH=1  leave the user PATH alone
#
# Downloads space3d-<tag>-<target>.zip and the release's SHA256SUMS, refuses to install when
# the archive's SHA-256 does not match, copies space3d.exe into the install dir and adds that
# dir to the user PATH. Works in Windows PowerShell 5.1 and PowerShell 7.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$repo = if ($env:SPACE3D_REPO) { $env:SPACE3D_REPO } else { 'SpaceCorps/Space3d' }
$dir = if ($env:SPACE3D_INSTALL_DIR) { $env:SPACE3D_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'space3d\bin' }
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

function Say($msg) { Write-Host "space3d-install: $msg" }

$arch = $env:PROCESSOR_ARCHITEW6432
if (-not $arch) { $arch = $env:PROCESSOR_ARCHITECTURE }
$target = switch ($arch) {
  'AMD64' { 'x86_64-pc-windows-msvc' }
  'ARM64' { 'aarch64-pc-windows-msvc' }
  default { throw "no prebuilt space3d for $arch; build from source (README `"Install`")" }
}

$tag = $env:SPACE3D_VERSION
if (-not $tag) {
  # The /releases/latest page redirects to /releases/tag/<tag>; no API token or rate limit.
  $req = [Net.WebRequest]::Create("https://github.com/$repo/releases/latest")
  $req.AllowAutoRedirect = $false
  $resp = $req.GetResponse()
  $location = $resp.Headers['Location']
  $resp.Close()
  $tag = ($location -split '/')[-1]
  if (-not $tag -or -not $tag.StartsWith('v')) { throw "could not find the latest release of $repo (got '$location')" }
}

$name = "space3d-$tag-$target"
$base = "https://github.com/$repo/releases/download/$tag"
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("space3d-install-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
  Say "downloading $name.zip ($tag)"
  $zip = Join-Path $tmp "$name.zip"
  Invoke-WebRequest -UseBasicParsing -Uri "$base/$name.zip" -OutFile $zip
  $sums = (Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS").Content
  if ($sums -is [byte[]]) { $sums = [Text.Encoding]::UTF8.GetString($sums) }

  # Lines are "<hash>  <file>" (or "<hash> *<file>").
  $want = $null
  foreach ($line in ($sums -split "`n")) {
    $parts = $line.Trim() -split '\s+', 2
    if ($parts.Count -eq 2 -and $parts[1].TrimStart('*') -eq "$name.zip") { $want = $parts[0].ToLowerInvariant() }
  }
  if (-not $want) { throw "SHA256SUMS of $tag does not list $name.zip" }
  $got = (Get-FileHash -Algorithm SHA256 -Path $zip).Hash.ToLowerInvariant()
  if ($got -ne $want) { throw "checksum mismatch for ${name}.zip: expected $want, got $got" }
  Say "checksum ok ($got)"

  Expand-Archive -Path $zip -DestinationPath $tmp -Force
  New-Item -ItemType Directory -Force -Path $dir | Out-Null
  Copy-Item -Force (Join-Path $tmp "$name\space3d.exe") (Join-Path $dir 'space3d.exe')
} finally {
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}

$exe = Join-Path $dir 'space3d.exe'
Say "installed $(& $exe --version) to $exe"

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not $env:SPACE3D_NO_MODIFY_PATH -and -not (($userPath -split ';') -contains $dir)) {
  [Environment]::SetEnvironmentVariable('Path', ($(if ($userPath) { "$userPath;" } else { '' }) + $dir), 'User')
  $env:Path = "$env:Path;$dir"
  Say "added $dir to your user PATH (open a new terminal to pick it up)"
}
Say 'next: space3d doctor   (lists what web / Android / iOS builds still need)'
