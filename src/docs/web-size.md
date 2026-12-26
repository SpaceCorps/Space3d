# Web download size

What a Space3d web build weighs, what `space3d build --target web --release` does to make it
smaller, and the measurements behind each step. Everything here is reproducible with the
scripts named below.

## What the CLI does for `--target web --release`

1. **Size-tuned Cargo profile.** It adds
   `--config profile.release.opt-level="s"`, `lto="fat"`, `codegen-units=1`, `panic="abort"`
   and `strip=true`. Cargo lets `--config` override the manifest, so this applies to this
   build only and your `[profile.release]` stays as it is for desktop builds.
   `--keep-profile` uses your own profile instead.
2. **`wasm-opt -Oz`** (binaryen) when it is on `PATH` or in `~/.space3d/tools`.
   `--install-tools` downloads binaryen `version_134.a` from its GitHub release, checks the
   archive's SHA-256 against the release's `.sha256` file and unpacks it into
   `~/.space3d/tools` (or `SPACE3D_TOOLS_DIR`). `--no-wasm-opt` skips the step.
3. **Precompressed copies.** Every `.wasm`, `.js`, `.html`, `.json`, `.gltf`/`.glb`/`.bin`,
   `.ttf`, `.wgsl` (and similar) file of at least 1 KiB gets a `.br` (brotli quality 11) and a
   `.gz` (gzip -9) next to it, if the copy is at least 10 % smaller. `--no-precompress` skips
   this. `space3d publish` ships them inside the web archive.
4. **Preload hints.** The default page and the template's `web/index.html` preload the `.wasm`
   and the JS glue, so the wasm download starts with the page.

wasm-bindgen's glue already compiles while downloading (`WebAssembly.instantiateStreaming`).
That needs the `.wasm` served as `application/wasm`, which also holds when it is sent as `.br`.

## Serving the precompressed files

`space3d serve` (`HttpServer::serve_dir` / `serve_spa` in `space3d-net`) sends `x.wasm.br` for
`x.wasm` when the request accepts `br` (then `.gz` for `gzip`), with `Content-Encoding` and
`Vary: Accept-Encoding`. The `Content-Type` stays the original file's. Other hosts:

| host | setting |
|---|---|
| nginx | `brotli_static on;` (ngx_brotli module) and `gzip_static on;` |
| Caddy | `file_server { precompressed br gzip }` |
| GitHub Pages, plain S3 | do not use precompressed files; Pages compresses with gzip on the fly |

## Measurements

Built 2026-12-07 on Windows 11 (Rust 1.98.1, wasm-bindgen 0.2.128, binaryen version_134.a)
from `origin/main` at afe5d72. Two apps:

* **hello**: the `basic` template from `space3d new` (a cube you move around, default engine
  features plus `stories` and `editor`).
* **city_demo**: `src/examples/city_demo` (particles, PBR, post; the largest example).

Sizes in KiB of the `.wasm` plus the JS glue. gzip is `gzip -9`, brotli is `brotli -q 11`, as
`src/scripts/web-size.sh` measures them.

### hello (`space3d new --template basic`)

| step | raw | gzip | brotli |
|---|---:|---:|---:|
| before: the CLI without wasm-opt (template profile: thin LTO, names kept) | 16 089 | 5 196 | 3 582 |
| before: the CLI with wasm-opt on `PATH` | 12 554 | 4 801 | 3 468 |
| fat LTO, 1 codegen unit, `panic = "abort"`, `strip` | 13 607 | 4 725 | 3 357 |
| … + wasm-opt -Oz | 12 537 | 4 689 | 3 400 |
| … + `opt-level = "s"` | 10 125 | 3 899 | 2 940 |
| **… + `opt-level = "s"` + wasm-opt -Oz (the new default)** | **9 524** | **3 926** | **2 996** |
| … + `opt-level = "z"` | 9 925 | 3 643 | 2 809 |
| … + `opt-level = "z"` + wasm-opt -Oz | 9 341 | 3 675 | 2 838 |
| new default without physics, audio, net, db (see below) | 8 542 | 3 508 | 2 697 |

### city_demo

| step | raw | gzip | brotli |
|---|---:|---:|---:|
| before: the CLI without wasm-opt (workspace profile: thin LTO) | 17 485 | 5 655 | 3 888 |
| before: the CLI with wasm-opt on `PATH` | 13 722 | 5 235 | 3 768 |
| `opt-level = "s"`, fat LTO, `strip` | 11 021 | 4 245 | 3 192 |
| **… + wasm-opt -Oz (the new default)** | **10 390** | **4 273** | **3 252** |

city_demo also downloads 17.7 MB of assets (textures, models, sky); those are not part of
this table.

### What changed, in short

* Uncompressed (a host that sends files as they are): hello **16.1 MB → 9.5 MB (−41 %)**,
  city_demo **17.5 MB → 10.4 MB (−41 %)**.
* gzip: hello 5.2 → 3.9 MB (−24 %), city_demo 5.7 → 4.3 MB (−24 %).
* brotli: hello 3.6 → 3.0 MB (−16 %), city_demo 3.9 → 3.3 MB (−16 %).
* Most of it is the profile. `opt-level = "s"` alone is about 25 % of the raw size. `strip`
  removes the 2.1 MB `name` section that the template's profile kept.
* **wasm-opt after the tuned profile cuts the raw size by about 6 % but makes the gzip and
  brotli output about 2 % larger**, at every optimization level we tried (-O2, -O3, -Os, -Oz).
  Before the tuned profile it helped both. The CLI keeps running it when it is installed
  (browsers compile the raw bytes) and no longer warns loudly when it is missing.
* `opt-level = "z"` would save another 4–5 % compressed. We kept `"s"` because `"z"` gives
  up more runtime speed in the renderer's and physics' hot loops. Set
  `[profile.release] opt-level = "z"` and pass `--keep-profile` if download size matters
  more to you.

### Where the bytes are (hello, before stripping)

`twiggy top` on the unstripped wasm, grouped by crate:

| part | KiB | share |
|---|---:|---:|
| read-only data (egui's embedded fonts ≈ 1.4 MB, the BRDF LUT, shaders) | 2 567 | 16 % |
| function names (removed by `strip`) | 2 149 | 14 % |
| `core` / `alloc` / `hashbrown` (generic code instantiated by everything) | 2 489 | 16 % |
| naga (shader translation; WebGPU and WebGL2) | 1 119 | 7 % |
| wgpu-core, wgpu-hal, wgpu | 1 128 | 7 % |
| egui, epaint and the text stack (harfrust, read-fonts, skrifa, vello_cpu) | 1 638 | 10 % |
| physics (parry3d, rapier3d) | 1 009 | 6 % |
| image decoders (jpeg, webp, tiff and others) | 704 | 4 % |
| space3d-render | 595 | 4 % |
| regex (tracing-subscriber's `EnvFilter`) | 273 | 2 % |

### Trimming engine features

`DefaultPlugins` adds a plugin for every enabled feature, so a game links physics, audio, net
and db even when it never uses them. A game that does not need them can turn them off for
every platform:

```toml
space3d = { version = "...", default-features = false, features = ["render", "platform", "assets", "scene", "ui"] }
```

The last row of the hello table is the template built this way: 982 KiB raw (−10 %) and
299 KiB brotli (−10 %) less than the new default. The template
keeps the default features, because its tests and stories use them. Whether `space3d new`
should start from a smaller set is an open question for the owner.

Not done in this round (candidates, measured above, each needs an API decision):

* **Fonts**: egui embeds four fonts (Ubuntu-Light, Hack, NotoEmoji, emoji-icon-font). Their
  brotli size is 688 KiB, and 421 KiB of that is the two emoji fonts. Making the emoji fonts
  optional, or fetching them lazily on the web, needs a `space3d-ui` feature and our own copy
  of egui's font setup. No CJK font is embedded; games add their own.
* **Image formats**: `space3d-assets` enables 13 `image` formats on every platform, about
  700 KiB raw on the web. Trimming them changes which files a game can load.
* **`EnvFilter` on the web** pulls in `regex` (273 KiB raw) for the in-game console's log
  filter.

## Time to first frame

`src/scripts/ttff.mjs` loads `src/scripts/ttff.html` in headless Chrome with WebGPU, with a fresh
profile each run. It records when `init()` resolves (download, compile and start of the wasm)
and when the first GPU submit happens. `MBPS=20` emulates a 20 Mbit/s link with 40 ms of
latency. Files are served by Caddy with `--precompressed br,gzip` (brotli on the wire). Seven
interleaved runs per variant; median (min–max) in ms:

| hello | brotli on the wire | init | first frame |
|---|---:|---:|---:|
| before (no wasm-opt) | 3 561 KiB | 3 081 (2 594–4 366) | 3 622 (3 103–4 858) |
| before (wasm-opt) | 3 447 KiB | 3 277 (2 554–6 048) | 3 833 (3 076–6 563) |
| `opt-level = "s"` | 2 920 KiB | 2 910 (1 850–3 100) | 3 431 (2 354–3 617) |
| **`opt-level = "s"` + wasm-opt (new default)** | 2 975 KiB | 2 657 (1 832–4 058) | 3 194 (2 351–4 579) |
| `opt-level = "z"` | 2 788 KiB | 3 039 (2 017–4 348) | 3 560 (2 514–4 869) |
| `opt-level = "z"` + wasm-opt | 2 818 KiB | 3 371 (2 514–4 718) | 3 906 (3 020–5 236) |

| city_demo (5 runs) | brotli on the wire | init | first frame |
|---|---:|---:|---:|
| before (no wasm-opt) | 3 868 KiB | 3 421 (2 331–4 740) | 4 002 (2 877–5 318) |
| before (wasm-opt) | 3 747 KiB | 3 743 (2 820–4 548) | 4 298 (3 393–5 128) |
| `opt-level = "s"` | 3 172 KiB | 4 131 (2 031–7 319) | 4 700 (2 574–7 893) |
| **`opt-level = "s"` + wasm-opt (new default)** | 3 231 KiB | 3 251 (2 687–4 879) | 3 873 (3 253–5 444) |

**Honest reading:** these runs shared the machine with several other Rust builds, so the
spread (1–5 s) is larger than the differences between variants. The new default has the
best or second-best median first frame in both apps, but the timings do not prove a
speed-up on their own. The download part does: at 20 Mbit/s, 590–640 KiB less brotli is
about 0.25 s, and on a host without compression 6.6–7.1 MB less is about 2.7–2.9 s. Re-run on an idle
machine for clean numbers.

## Context: other engines

The comparison article quotes three.js at about 157 KB gzipped and Defold at about 1 MB for
an empty HTML5 project. Space3d's hello build is now 3.9 MB gzipped (3.0 MB brotli). That is
still 3–4× Defold and about 25× three.js, which is a renderer library without a UI toolkit,
physics or asset pipeline. The remaining big parts are the GPU stack (wgpu + naga, about
2.2 MB raw before stripping) and the egui UI stack with its fonts.

## Reproduce

```sh
# sizes of a build (one Markdown row per file, plus totals)
bash src/scripts/web-size.sh dist/web hello

# time to first frame: copy the probe into the build, serve it with precompression, measure
cp src/scripts/ttff.html dist/web/
caddy file-server --root dist/web --listen 127.0.0.1:8711 --precompressed br,gzip &
MBPS=20 node src/scripts/ttff.mjs "<path to chrome>" 7 "http://127.0.0.1:8711/ttff.html?bin=<name>"
```

The step-by-step variants above were built with
`cargo build --release --target wasm32-unknown-unknown --config profile.release.<key>=<value>`,
then `wasm-bindgen --target web` and `wasm-opt <level>` with the features listed in
`WASM_OPT_FEATURES` (`src/crates/space3d-cli/src/commands/build.rs`).

## Troubleshooting

* **`sccache` on Windows**: building `web-sys` through `RUSTC_WRAPPER=sccache` fails with
  "The filename or extension is too long (os error 206)", because its feature list exceeds the
  Windows command-line limit and sccache passes it on the command line. Build web targets with
  `RUSTC_WRAPPER=` (empty).
* **wasm-bindgen mismatch**: a new project resolves the newest `wasm-bindgen` crate, which
  can be newer than the installed `wasm-bindgen` CLI. `space3d build --target web
  --install-tools` installs the matching CLI.
