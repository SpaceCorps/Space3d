#Requires -Version 7.0
# A dependency-free build of one Windows game against the released native player.
[CmdletBinding()]
param([switch] $Test)

$ErrorActionPreference = 'Stop'
if (!$IsWindows -or [Runtime.InteropServices.RuntimeInformation]::ProcessArchitecture -ne 'X64') {
    throw 'This starter uses the Windows x64 Space3d player.'
}
Push-Location $PSScriptRoot
try {
    $out = Join-Path $PSScriptRoot 'out'
    [void][IO.Directory]::CreateDirectory($out)
    $wire = Join-Path $out 'wire.rs'
    $dll = Join-Path $out 'space3d_dotnet_native.dll'
    $sdk = Join-Path $out 'libplayer.rlib'
    $stamp = Join-Path $out 'sdk.version'
    $toolchain = '1.101.0-x86_64-pc-windows-msvc'
    $commit = '1c0b9f44740b0e75c998188dcc047ecb784adaac'
    $wireHash = 'D3E5AC7AFB6E48E79081549969C5DC558B43BBBD77BAE27E428A7FACC1C270E3'
    $dllHash = '6E7F7D2ABA8146E8CB036BE951A0BF384A83BFA747D2D2F5C056704CF18357D6'
    $archiveHash = '277BB680E28225334A0ED40CF4863ADBCE450C3E5D085DE0D129C09E9A163017'

    # Keep the layout source and binary on the same release even in a checkout of main.
    if (!(Test-Path -LiteralPath $wire)) {
        Invoke-WebRequest "https://raw.githubusercontent.com/SpaceCorps/Space3d/$commit/src/crates/space3d-dotnet-wire/src/lib.rs" -OutFile $wire
    }
    if ((Get-FileHash -LiteralPath $wire).Hash -ne $wireHash) {
        throw 'Unexpected wire layout. Remove out/wire.rs to fetch it again.'
    }
    if (!(Test-Path -LiteralPath $dll)) {
        $archive = Join-Path $out 'native.zip'
        Invoke-WebRequest 'https://github.com/SpaceCorps/Space3d/releases/download/v0.3.0/space3d-dotnet-win-x64-signed.zip' -OutFile $archive
        if ((Get-FileHash -LiteralPath $archive).Hash -ne $archiveHash) {
            throw 'Unexpected Space3d archive.'
        }
        $zip = [IO.Compression.ZipFile]::OpenRead($archive)
        try {
            $entry = $zip.GetEntry('native/space3d_dotnet_native.dll')
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $dll)
        } finally {
            $zip.Dispose()
        }
    }
    if ((Get-FileHash -LiteralPath $dll).Hash -ne $dllHash) {
        throw 'Unexpected player binary. Remove out/space3d_dotnet_native.dll to fetch it again.'
    }

    $flags = @("+$toolchain", '--edition=2024', '-Cpanic=abort')
    $version = "$toolchain $wireHash $((Get-FileHash -LiteralPath 'player.rs').Hash)"
    if (!(Test-Path $sdk) -or !(Test-Path $stamp) -or (Get-Content $stamp -Raw).Trim() -ne $version) {
        rustc @flags --crate-type=rlib --crate-name player player.rs -o $sdk
        if ($LASTEXITCODE) { throw 'SDK build failed.' }
        Set-Content $stamp $version
    }
    rustc @flags -Clinker=rust-lld --extern "player=$sdk" game.rs -o out/game.exe
    if ($LASTEXITCODE) { throw 'Game build failed.' }
    if ($Test) {
        & "$out/game.exe" --test
        if ($LASTEXITCODE) { throw 'Movement check failed.' }
    }
} finally {
    Pop-Location
}
