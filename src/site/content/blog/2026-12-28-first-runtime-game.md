---
title: Your first gameplay edit with the Space3d 0.4.0 runtime
description: Install the signed Windows SDK, test a Rust movement change and compare the engine binaries in the Rust and .NET downloads.
date: 2026-12-28
slug: first-runtime-game
tags: [rust, dotnet, tutorial]
---

The ball in the starter game moves three units in a second. Let’s make it move four, prove that the change reached the simulation, and check exactly which engine ran it.

These steps use **Windows x64**, PowerShell 7, Python 3.11 or newer and Rust 1.98.1 for the MSVC target. If you have Rustup, the starter’s toolchain file selects the compiler. You also need the Windows SDK and the Visual Studio C++ build tools. You can follow the entire Rust example without installing .NET or the Space3d CLI.

## Verify the download

From the [downloads page](/downloads/), save the **Native Rust** Windows x64 ZIP and its matching checksum under **Signatures and SHA-256 checksums** in a new folder. Use the [0.4.0 release](https://github.com/SpaceCorps/Space3d/releases/tag/v0.4.0) if a newer version is shown. Open PowerShell in that folder.

```powershell
$ErrorActionPreference = 'Stop'
function Expand-CheckedSdk($zip, $destination) {
    $expected = ((Get-Content "$zip.sha256" -Raw).Trim() -split '\s+')[0]
    if ((Get-FileHash $zip -Algorithm SHA256).Hash -ne $expected) {
        throw "Checksum mismatch for $zip"
    }
    if (Test-Path $destination) { throw "Choose a fresh folder for $destination" }
    Expand-Archive -LiteralPath $zip -DestinationPath $destination
}

Expand-CheckedSdk 'space3d-runtime-win-x64-signed.zip' './sdk'
$engine = './sdk/bin/space3d.dll'
$signature = Get-AuthenticodeSignature -FilePath $engine
$signature | Select-Object Status, @{Name='Publisher'; Expression={$_.SignerCertificate.Subject}}
```

Continue only if the status is **Valid** and the publisher is **SpaceCorps Technology AB**. The checksum verifies the whole archive. The signature tells you who signed the engine DLL.

For an independent check of the SDK file list, save the Windows catalog and its checksum in the same folder. Compare the catalog’s SHA-256 hash with the checksum, then run these commands.

```powershell
$catalog = './space3d-runtime-win-x64-signed.cat'
Test-FileCatalog -Path ./sdk/manifest.json -CatalogFilePath $catalog
Get-AuthenticodeSignature -FilePath $catalog |
    Select-Object Status, @{Name='Publisher'; Expression={$_.SignerCertificate.Subject}},
        @{Name='Timestamped'; Expression={$null -ne $_.TimeStamperCertificate}}
```

Look for **Valid** in both checks, the same publisher, and **True** for the timestamp. The catalog signs `manifest.json`. Its file list contains the expected SHA-256 hashes for the rest of the SDK.

## Change a rule and test it

Keep the SDK directory intact. Copy the starter into its own project so your edits survive SDK upgrades.

```powershell
$env:SPACE3D_SDK = (Resolve-Path './sdk').Path
Copy-Item './sdk/starter' './pilot' -Recurse
python ./pilot/build.py --test
```

Look for `After one second x=3.0000`. The test holds the right arrow for a simulated second. The game reads the previous position at the start of each tick. That is why the test runs **61 ticks** to observe 60 movement updates.

Open `pilot/game.rs` and change the value of `SPEED` from `3.0` to `4.0`. Save the file, then run both builds.

```powershell
python ./pilot/build.py --test
python ./pilot/build.py --release --test
Get-FileHash $engine, './pilot/out/space3d.dll'
```

Both tests should now print `After one second x=4.0000`. The two hashes should match. The release flag changes how the **game** is optimized. Both builds use the same optimized engine. The printed compile and link time excludes the simulation test and SDK checks. To steer the ball yourself, run `python ./pilot/build.py --run`.

On one Windows x64 machine with a Ryzen 9 7950X3D, the signed 0.4.0 SDK produced the following results. Each row is a single run of the starter commands above.

| Build | Compile and link | Final x |
| --- | ---: | ---: |
| Original game | 292.1 ms | 3.0000 |
| Edited game | 262.9 ms | 4.0000 |
| Optimized edit | 319.8 ms | 4.0000 |

This small example calls `rustc` directly. A larger Cargo project may also spend time building dependencies or waiting for the shared build directory.

If the compiler check fails, compare `rustc -vV` from inside `pilot` with the `rustc` entry in `sdk/manifest.json`. Both the version and the host target matter. The Rust SDK includes compiler-specific metadata for games that use native Rust types.

## Check the C# package

Download the Windows x64 **.NET Test SDK** and its checksum from the same release. In the same PowerShell window, run the following commands.

```powershell
Expand-CheckedSdk 'space3d-dotnet-win-x64-signed.zip' './dotnet'
Get-FileHash $engine, './dotnet/native/runtime/space3d.dll'
```

The two hashes should be identical. The file one level up, `native/Space3d.dll`, is the managed wrapper. Windows treats those two names as the same filename, so keep the `runtime` subfolder and its matching Rust standard library together.

For a Windows C# game, the signed starter includes a sample game, references, player, tests and server. Keep that set together. Its bundle ID is computed from its references and can differ from the Web bundle’s ID.

For other platforms, start with the [.NET setup guide](https://github.com/SpaceCorps/Space3d/blob/v0.4.0/src/dotnet/README.md). To understand the interface shared by the two languages, read [One Rust engine for Rust and C# games](/blog/space3d-unified-runtime/).

## Enable DLSS Super Resolution in a native Rust game

Games that use the full Rust renderer can add NVIDIA DLSS Super Resolution in Quality mode. The small starter above uses the portable player interface. To try the renderer controls, start with the [native Rust example](https://github.com/SpaceCorps/Space3d/blob/v0.4.0/src/runtime/dlss/probe.rs).

We verified this path on Windows x64 with an RTX GPU and Vulkan. The public archive includes the Space3d integration source. **No NVIDIA SDK files are bundled.** Obtain the [NVIDIA SDK](https://github.com/NVIDIA/DLSS/releases/tag/v310.9.16) separately and review [its terms](https://github.com/NVIDIA/DLSS/blob/v310.9.16/LICENSE.txt) before distributing a game. Install the Vulkan SDK and LLVM with libclang.

In an x64 Visual Studio developer shell, set `DLSS_SDK` and `VULKAN_SDK` to those SDK directories. If needed, point `LIBCLANG_PATH` at the directory containing libclang. From the extracted Space3d SDK, substitute your game's executable folder in the following command. Keep that folder outside the SDK.

```powershell
python dlss/enable.py --game-dir ../my-game/out --test
```

The command builds a provider against the existing engine and checks five frames, including a toggle and a resize. It then copies `space3d_dlss.dll` and NVIDIA’s `nvngx_dlss.dll` beside the game. When upgrading the engine, move the previous pair out of the game folder before rebuilding the provider.

Before initializing the renderer, insert `space3d::render::DlssRequest(project_uuid_as_u128)` as an app resource with a persistent project UUID. Add `space3d::render::DlssView(camera_entity)` for the main HDR post-processing camera. After rendering, `renderer.dlss_input()` reports the input resolution of a frame that actually used DLSS. Without a compatible provider the standard renderer takes over. Frame Generation is outside the scope of this integration.
