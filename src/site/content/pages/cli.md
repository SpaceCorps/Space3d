---
title: The space3d command-line tool
description: Reference for the space3d CLI: install it with cargo, check the machine with doctor, scaffold games with new, then run, test, build, serve, edit and publish them.
path: cli
---
# The `space3d` command-line tool

`space3d` is the command-line tool of the Space3d game engine. It scaffolds a game, runs it on the desktop or headless, runs the tests (including golden screenshots), builds for desktop, web, Android and iOS, serves the web build, opens the editor and the storybook, and publishes releases to GitHub. It is also the tool surface for AI agents such as Claude Code: every step of the build, test and look loop is a command with text output. There is no MCP server; the CLI is the interface.

## Install

[Download the CLI for your platform](/downloads/) or see the [GitHub release](https://github.com/SpaceCorps/Space3d/releases/latest) for all builds and SHA-256 checksums.

### Windows: prefer the signed release

Use the signed ZIP and its matching checksum from the same official release. For [Space3D v0.5.0](https://github.com/SpaceCorps/Space3d/releases/tag/v0.5.0), choose the matching architecture:

- Windows x64: [signed ZIP](https://github.com/SpaceCorps/Space3d/releases/download/v0.5.0/space3d-v0.5.0-x86_64-pc-windows-msvc-signed.zip) and [SHA-256](https://github.com/SpaceCorps/Space3d/releases/download/v0.5.0/space3d-v0.5.0-x86_64-pc-windows-msvc-signed.zip.sha256).
- Windows ARM64: [signed ZIP](https://github.com/SpaceCorps/Space3d/releases/download/v0.5.0/space3d-v0.5.0-aarch64-pc-windows-msvc-signed.zip) and [SHA-256](https://github.com/SpaceCorps/Space3d/releases/download/v0.5.0/space3d-v0.5.0-aarch64-pc-windows-msvc-signed.zip.sha256).

Save the archive and its checksum in a new folder. In PowerShell, use the actual filename for your architecture:

```powershell
$zip = 'space3d-v0.5.0-x86_64-pc-windows-msvc-signed.zip'
$parts = (Get-Content -LiteralPath "$zip.sha256" -Raw).Trim() -split '\s+', 2
if ($parts.Count -ne 2 -or $parts[0] -notmatch '^[0-9a-fA-F]{64}

Games still build with Rust 1.98 or newer (install it from [rustup.rs](https://rustup.rs)). To build the CLI from source instead (git and a C linker; it compiles for a few minutes the first time):

```sh
cargo install --git https://github.com/SpaceCorps/Space3d space3d-cli --locked
```

There are no npm, PyPI or Homebrew packages yet. `space3d doctor` lists what is installed for each platform (desktop, web, Android, iOS) and prints the exact command for anything missing, such as `rustup target add wasm32-unknown-unknown`.

## Commands

| Command | What it does |
| --- | --- |
| `space3d new <name>` | Scaffold a game: `--template basic`, `3d` or `multiplayer`; `--dir`, `--space3d-path`, `--git`, `--targets`, `--no-ci`, `--force` |
| `space3d run` | Run the game on this desktop; `--release`, `--frames <n>` to quit after n frames, `--headless` for no window |
| `space3d test` | Run the tests, including input simulation and golden screenshots, and summarize failures |
| `space3d build` | Build for `desktop`, `web`, `android` or `ios` (`--target`, `--release`) |
| `space3d serve` | Build for the web and serve it on `http://localhost:8080`; `--watch` rebuilds on save |
| `space3d editor` | Open the project's scene in the editor: hierarchy, inspector, gizmos, play, pause and step |
| `space3d stories` | Run the storybook viewer of the project's UI and scenes |
| `space3d publish` | Build release artifacts and publish them as a GitHub release (`--tag vX.Y.Z`) |
| `space3d ci` | Continuous-integration helpers |
| `space3d assets` | Browse open models and effects, verify downloads, export credits and check asset budgets |
| `space3d doctor` | Check the toolchain and platform SDKs and print fixes |
| `space3d bench` | Run the project's benchmarks |

Run `space3d <command> --help` for every option of a command.

## A first session

```sh
space3d new asteroids --template 3d
cd asteroids
space3d test
space3d run --headless --frames 120
space3d serve
```

`space3d test` writes a report and, the first time, creates golden screenshots under `tests/__screenshots__/` that you review and commit. `space3d run --headless` renders offscreen, so nothing opens on your screen.

## For agents

Read the [For agents](/agents/) page for when to reach for Space3d and how to call the CLI, the [setup text](/claude/SETUP.md) for the paste-in prompt, and the [documentation](/docs/) for the engine itself. The source of the tool is the `space3d-cli` crate in the [repository](https://github.com/SpaceCorps/Space3d/tree/main/src/crates/space3d-cli).

## Find a model or sound effect

Try the [interactive asset search](/#catalog) to get commands for a specific file. The CLI catalog works offline. Fetch needs a connection only for a missing asset. Use `--json` on any assets command to integrate it with an agent or a build.

```sh
space3d assets sources
space3d assets search "tree oak" --kind model
space3d assets search "wood" --kind sound --format ogg
space3d assets show nature-tree-oak
space3d assets fetch nature-tree-oak
space3d assets fetch sfx-oga-footsteps-wood01
space3d assets inspect assets/models/nature-tree-oak.glb --max-triangles 10000
space3d assets verify
space3d assets credits
space3d assets guide
```

Keep the JSON receipts in `space3d-assets/` with the project. Make optimized copies under new names. See the [catalog, licenses and Blender example](https://github.com/SpaceCorps/Space3d/blob/main/src/docs/open-assets.md).
 -or
    $parts[1].TrimStart('*') -cne $zip -or
    (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $parts[0]) {
    throw 'Archive checksum or filename mismatch'
}
```

Only after the checksum matches, extract the archive to a fresh folder. Find the extracted `space3d.exe` and check its Authenticode signature (substitute its actual path):

```powershell
$sig = Get-AuthenticodeSignature -LiteralPath 'C:\path\to\extracted\space3d.exe'
if ($sig.Status -ne 'Valid' -or $null -eq $sig.SignerCertificate -or
    $sig.SignerCertificate.GetNameInfo(
        [System.Security.Cryptography.X509Certificates.X509NameType]::SimpleName, $false
    ) -cne 'SpaceCorps Technology AB' -or $null -eq $sig.TimeStamperCertificate) {
    throw 'Expected valid, timestamped SpaceCorps Technology AB signature'
}
$sig.SignerCertificate.Subject
```

Proceed only with a **Valid** signature, publisher **SpaceCorps Technology AB**, and a timestamp certificate present. If any check fails, stop. Add the directory containing the verified executable to your PATH, then run `space3d --version` and `space3d doctor`.

The current Windows convenience installer (`install.ps1`) still selects the original unsigned archive and its original checksum list. It does not install the signed release, so use the manual signed path above instead.

### macOS / Linux

The shell installer downloads the latest CLI, checks its checksum and adds it to your PATH:

```sh
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/SpaceCorps/Space3d/main/install.sh | sh
space3d --version
space3d doctor
```

Games still build with Rust 1.98 or newer (install it from [rustup.rs](https://rustup.rs)). To build the CLI from source instead (git and a C linker; it compiles for a few minutes the first time):

```sh
cargo install --git https://github.com/SpaceCorps/Space3d space3d-cli --locked
```

There are no npm, PyPI or Homebrew packages yet. `space3d doctor` lists what is installed for each platform (desktop, web, Android, iOS) and prints the exact command for anything missing, such as `rustup target add wasm32-unknown-unknown`.

## Commands

| Command | What it does |
| --- | --- |
| `space3d new <name>` | Scaffold a game: `--template basic`, `3d` or `multiplayer`; `--dir`, `--space3d-path`, `--git`, `--targets`, `--no-ci`, `--force` |
| `space3d run` | Run the game on this desktop; `--release`, `--frames <n>` to quit after n frames, `--headless` for no window |
| `space3d test` | Run the tests, including input simulation and golden screenshots, and summarize failures |
| `space3d build` | Build for `desktop`, `web`, `android` or `ios` (`--target`, `--release`) |
| `space3d serve` | Build for the web and serve it on `http://localhost:8080`; `--watch` rebuilds on save |
| `space3d editor` | Open the project's scene in the editor: hierarchy, inspector, gizmos, play, pause and step |
| `space3d stories` | Run the storybook viewer of the project's UI and scenes |
| `space3d publish` | Build release artifacts and publish them as a GitHub release (`--tag vX.Y.Z`) |
| `space3d ci` | Continuous-integration helpers |
| `space3d assets` | Browse open models and effects, verify downloads, export credits and check asset budgets |
| `space3d doctor` | Check the toolchain and platform SDKs and print fixes |
| `space3d bench` | Run the project's benchmarks |

Run `space3d <command> --help` for every option of a command.

## A first session

```sh
space3d new asteroids --template 3d
cd asteroids
space3d test
space3d run --headless --frames 120
space3d serve
```

`space3d test` writes a report and, the first time, creates golden screenshots under `tests/__screenshots__/` that you review and commit. `space3d run --headless` renders offscreen, so nothing opens on your screen.

## For agents

Read the [For agents](/agents/) page for when to reach for Space3d and how to call the CLI, the [setup text](/claude/SETUP.md) for the paste-in prompt, and the [documentation](/docs/) for the engine itself. The source of the tool is the `space3d-cli` crate in the [repository](https://github.com/SpaceCorps/Space3d/tree/main/src/crates/space3d-cli).

## Find a model or sound effect

Try the [interactive asset search](/#catalog) to get commands for a specific file. The CLI catalog works offline. Fetch needs a connection only for a missing asset. Use `--json` on any assets command to integrate it with an agent or a build.

```sh
space3d assets sources
space3d assets search "tree oak" --kind model
space3d assets search "wood" --kind sound --format ogg
space3d assets show nature-tree-oak
space3d assets fetch nature-tree-oak
space3d assets fetch sfx-oga-footsteps-wood01
space3d assets inspect assets/models/nature-tree-oak.glb --max-triangles 10000
space3d assets verify
space3d assets credits
space3d assets guide
```

Keep the JSON receipts in `space3d-assets/` with the project. Make optimized copies under new names. See the [catalog, licenses and Blender example](https://github.com/SpaceCorps/Space3d/blob/main/src/docs/open-assets.md).
