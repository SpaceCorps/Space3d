//! `space3d build --target desktop|web|android|ios`.

use super::{cargo_flags, profile_dir};
use crate::Ctx;
use crate::args::{BuildArgs, CargoSel, Platform};
use crate::process::{Cmd, which};
use crate::project::Project;
use crate::tools::{self, ANDROID_TARGET, IOS_SIM_TARGET, IOS_TARGET, WASM_TARGET};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

/// Build for `args.target`; returns the output directory.
pub fn run(ctx: &Ctx, args: &BuildArgs) -> Result<PathBuf> {
    let project = Project::load(&ctx.cwd, args.cargo.package.as_deref())?;
    build(ctx, &project, args)
}

/// Build an already loaded project.
pub fn build(ctx: &Ctx, project: &Project, args: &BuildArgs) -> Result<PathBuf> {
    let out = args
        .out
        .as_ref()
        .map(|o| if o.is_absolute() { o.clone() } else { ctx.cwd.join(o) })
        .unwrap_or_else(|| project.dist_dir(args.target.name()));
    match args.target {
        Platform::Desktop => desktop(ctx, project, &args.cargo, &out),
        Platform::Web => web(ctx, project, args, &out),
        Platform::Android => android(ctx, project, &args.cargo, &out),
        Platform::Ios => ios(ctx, project, &args.cargo, args.sim, &out),
    }?;
    Ok(out)
}

fn with_package(sel: &CargoSel, project: &Project) -> CargoSel {
    let mut sel = sel.clone();
    sel.package.get_or_insert_with(|| project.package().name.clone());
    sel
}

/// Executable file name on this OS.
pub fn exe_name(bin: &str) -> String {
    format!("{bin}{}", std::env::consts::EXE_SUFFIX)
}

fn desktop(ctx: &Ctx, project: &Project, sel: &CargoSel, out: &Path) -> Result<()> {
    let bin = project.package().main_bin(sel.bin.as_deref())?;
    let cmd = cargo_flags(
        Cmd::cargo("build").cwd(project.dir()),
        &with_package(sel, project),
        Some(&bin),
    );
    ctx.exec.run(&cmd)?;
    let exe = project.target_dir.join(profile_dir(sel.release)).join(exe_name(&bin));
    stage(ctx, &exe, &out.join(exe_name(&bin)))?;
    copy_assets(ctx, project, out)?;
    finish(ctx, "desktop", out);
    Ok(())
}

// ------------------------------------------------------------------------------------ web

/// wasm-opt flags matching the WebAssembly features rustc enables for wasm32 by default.
pub const WASM_OPT_FEATURES: [&str; 6] = [
    "--enable-bulk-memory",
    "--enable-nontrapping-float-to-int",
    "--enable-sign-ext",
    "--enable-mutable-globals",
    "--enable-reference-types",
    "--enable-multivalue",
];

fn web(ctx: &Ctx, project: &Project, args: &BuildArgs, out: &Path) -> Result<()> {
    if !tools::has_target(&ctx.exec, project.dir(), WASM_TARGET) {
        let msg = format!("the {WASM_TARGET} target is not installed; run:\n    rustup target add {WASM_TARGET}");
        if !ctx.exec.dry_run {
            bail!(msg);
        }
        eprintln!("[dry-run] {msg}");
    }
    let sel = &args.cargo;
    let bin = project.package().main_bin(sel.bin.as_deref())?;
    let mut cargo = cargo_flags(
        Cmd::cargo("build").cwd(project.dir()),
        &with_package(sel, project),
        Some(&bin),
    )
    .args(["--target", WASM_TARGET]);
    if sel.release && !args.keep_profile {
        cargo = web_release_profile(cargo);
    }
    ctx.exec.run(&cargo)?;
    let wasm = project
        .target_dir
        .join(WASM_TARGET)
        .join(profile_dir(sel.release))
        .join(format!("{bin}.wasm"));

    let wasm_bindgen = ensure_wasm_bindgen(ctx, project, args.install_tools)?;
    if !ctx.exec.dry_run {
        std::fs::create_dir_all(out).with_context(|| format!("creating {}", out.display()))?;
    }
    ctx.exec.run(
        &Cmd::new(&wasm_bindgen)
            .args(["--target", "web", "--no-typescript", "--out-name", &bin, "--out-dir"])
            .arg(out)
            .arg(&wasm),
    )?;
    let bg = out.join(format!("{bin}_bg.wasm"));
    if sel.release && !args.no_wasm_opt {
        let wasm_opt = match tools::wasm_opt() {
            Some(p) => Some(p),
            None if args.install_tools => Some(install_binaryen(ctx)?),
            None => {
                eprintln!(
                    "note: wasm-opt (binaryen) not found: the .wasm stays about 6% larger \
                     uncompressed (about the same as .br/.gz, src/docs/web-size.md); \
                     `--install-tools` downloads binaryen {}",
                    tools::BINARYEN_VERSION
                );
                None
            }
        };
        if let Some(wasm_opt) = wasm_opt {
            ctx.exec.run(&wasm_opt_cmd(&wasm_opt, &bg))?;
        }
    }

    let web_dir = project.dir().join("web");
    if web_dir.is_dir() {
        copy_dir(ctx, &web_dir, out)?;
    } else if !ctx.exec.dry_run {
        std::fs::write(out.join("index.html"), default_index_html(&bin))?;
    }
    copy_assets(ctx, project, out)?;
    if sel.release && !args.no_precompress {
        if ctx.exec.dry_run {
            eprintln!(
                "[dry-run] precompress {}/ (.br + .gz next to each compressible file)",
                out.display()
            );
        } else {
            precompress_dir(out)?;
        }
    }
    if !ctx.exec.dry_run
        && let Ok(meta) = std::fs::metadata(&bg)
    {
        let mib = |n: u64| n as f64 / (1024.0 * 1024.0);
        let mut line = format!("{} is {:.2} MiB", bg.display(), mib(meta.len()));
        if let Ok(br) = std::fs::metadata(compressed_path(&bg, "br")) {
            line += &format!(" ({:.2} MiB as .br)", mib(br.len()));
        }
        eprintln!("{line}");
    }
    finish(ctx, "web", out);
    Ok(())
}

/// Cargo profile settings of `space3d build --target web --release` (src/docs/web-size.md), passed
/// as `--config profile.release.<key>=<value>`: Cargo lets config override the manifest, so they
/// win over the project's `[profile.release]` for this build only. `--keep-profile` skips them.
pub const WEB_RELEASE_PROFILE: [(&str, &str); 5] = [
    ("opt-level", "\"s\""),
    ("lto", "\"fat\""),
    ("codegen-units", "1"),
    ("panic", "\"abort\""),
    ("strip", "true"),
];

/// Add [`WEB_RELEASE_PROFILE`] to a `cargo build` command.
pub fn web_release_profile(mut cmd: Cmd) -> Cmd {
    for (key, value) in WEB_RELEASE_PROFILE {
        cmd = cmd.arg("--config").arg(format!("profile.release.{key}={value}"));
    }
    cmd
}

/// `wasm-opt -Oz` in place, with the features rustc enables, dropping names and producers.
pub fn wasm_opt_cmd(wasm_opt: &Path, wasm: &Path) -> Cmd {
    Cmd::new(wasm_opt)
        .arg("-Oz")
        .args(WASM_OPT_FEATURES)
        .args(["--strip-debug", "--strip-producers"])
        .arg(wasm)
        .arg("-o")
        .arg(wasm)
}

/// Download binaryen [`tools::BINARYEN_VERSION`] for this OS into [`tools::tools_dir`], verify
/// its SHA-256 against the release's `.sha256` file, unpack it; returns the `wasm-opt` path.
fn install_binaryen(ctx: &Ctx) -> Result<PathBuf> {
    let version = tools::BINARYEN_VERSION;
    let dir = tools::tools_dir().context("no home directory to install binaryen into; set SPACE3D_TOOLS_DIR")?;
    let exe = tools::installed_wasm_opt(&dir, version);
    if exe.is_file() {
        return Ok(exe);
    }
    let archive =
        tools::binaryen_archive(version, std::env::consts::OS, std::env::consts::ARCH).with_context(|| {
            format!(
                "binaryen has no prebuilt wasm-opt for {}-{}; install it with your package manager",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        })?;
    let url = format!("https://github.com/WebAssembly/binaryen/releases/download/{version}/{archive}");
    if ctx.exec.dry_run {
        eprintln!(
            "[dry-run] download {url} (checking {url}.sha256) and unpack it into {}",
            dir.display()
        );
        return Ok(exe);
    }
    eprintln!("downloading binaryen {version} ({url})");
    let http = space3d_net::Http::with_config(space3d_net::HttpConfig {
        timeout: Some(std::time::Duration::from_secs(900)),
        ..Default::default()
    });
    let get = |url: String| -> Result<Vec<u8>> {
        let res = space3d_tasks::runtime()
            .block_on(http.fetch(space3d_net::HttpRequest::get(url.clone())))
            .and_then(|r| r.error_for_status())
            .with_context(|| format!("downloading {url}"))?;
        Ok(res.body)
    };
    let sum_text = String::from_utf8_lossy(&get(format!("{url}.sha256"))?).into_owned();
    let want = tools::parse_sha256_line(&sum_text).with_context(|| format!("no SHA-256 in {url}.sha256"))?;
    let bytes = get(url.clone())?;
    let got = sha256_hex(&bytes);
    if got != want {
        bail!("checksum mismatch for {archive}: expected {want}, got {got}; nothing was installed");
    }
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    std::fs::write(dir.join(&archive), &bytes)?;
    // Relative paths with `cwd`: GNU tar (Git Bash on Windows) reads `C:\…` as a remote host.
    let unpacked = ctx.exec.run(&Cmd::new("tar").args(["-xzf", &archive]).cwd(&dir));
    let _ = std::fs::remove_file(dir.join(&archive));
    unpacked?;
    anyhow::ensure!(exe.is_file(), "{} is missing after unpacking {archive}", exe.display());
    eprintln!("installed wasm-opt into {}", exe.display());
    Ok(exe)
}

/// Lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Extensions `precompress_dir` compresses (already-compressed formats such as PNG, JPEG, KTX2
/// with supercompression, MP3 or OGG gain nothing).
pub const COMPRESSIBLE: [&str; 18] = [
    "wasm", "js", "mjs", "html", "css", "json", "ron", "txt", "svg", "wgsl", "gltf", "glb", "bin", "obj", "ttf", "otf",
    "hdr", "wav",
];

/// `file.wasm` → `file.wasm.br`.
pub fn compressed_path(path: &Path, ext: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".");
    s.push(ext);
    PathBuf::from(s)
}

/// Write `<file>.br` (brotli, quality 11) and `<file>.gz` (gzip -9) next to every
/// [`COMPRESSIBLE`] file below `dir` that is at least 1 KiB and shrinks by 10 % or more, so a
/// static host (`space3d serve`, nginx `gzip_static`/`brotli_static`, Caddy `precompressed`)
/// sends the small copy with `Content-Encoding`. Stale `.br`/`.gz` copies are replaced.
pub fn precompress_dir(dir: &Path) -> Result<()> {
    let mut files = Vec::new();
    collect_files(dir, &mut files)?;
    for file in files {
        let ext = file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !COMPRESSIBLE.contains(&ext.as_str()) {
            continue;
        }
        let data = std::fs::read(&file).with_context(|| format!("reading {}", file.display()))?;
        for (kind, packed) in [("br", brotli_bytes(&data)?), ("gz", gzip_bytes(&data)?)] {
            let target = compressed_path(&file, kind);
            if data.len() >= 1024 && packed.len() * 10 <= data.len() * 9 {
                std::fs::write(&target, packed).with_context(|| format!("writing {}", target.display()))?;
            } else if target.exists() {
                std::fs::remove_file(&target)?;
            }
        }
    }
    Ok(())
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            collect_files(&entry.path(), out)?;
        } else {
            out.push(entry.path());
        }
    }
    Ok(())
}

/// Brotli at quality 11 with a 16 MiB window (`brotli -q 11`).
pub fn brotli_bytes(data: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(data.len() / 3);
    let params = brotli::enc::BrotliEncoderParams {
        quality: 11,
        lgwin: 24,
        size_hint: data.len(),
        ..Default::default()
    };
    brotli::BrotliCompress(&mut &data[..], &mut out, &params)?;
    Ok(out)
}

/// gzip at the best level (`gzip -9`).
pub fn gzip_bytes(data: &[u8]) -> Result<Vec<u8>> {
    use std::io::Write;
    let mut enc = flate2::write::GzEncoder::new(Vec::with_capacity(data.len() / 3), flate2::Compression::best());
    enc.write_all(data)?;
    Ok(enc.finish()?)
}

/// Find a `wasm-bindgen` CLI matching the project's locked `wasm-bindgen` crate, installing it
/// with `install` (else explaining how). Returns the program to run.
fn ensure_wasm_bindgen(ctx: &Ctx, project: &Project, install: bool) -> Result<String> {
    let wanted = project.locked_version("wasm-bindgen");
    let installed = tools::wasm_bindgen_cli_version(&ctx.exec);
    match wasm_bindgen_status(wanted.as_deref(), installed.as_deref()) {
        WasmBindgenStatus::Ok => Ok("wasm-bindgen".into()),
        status => {
            let version = wanted
                .clone()
                .unwrap_or_else(|| "<version of wasm-bindgen in Cargo.lock>".into());
            let install_cmd = tools::wasm_bindgen_install_cmd(&version);
            let problem = match status {
                WasmBindgenStatus::Missing => "wasm-bindgen CLI not found".to_owned(),
                WasmBindgenStatus::Mismatch => format!(
                    "wasm-bindgen CLI {} does not match the wasm-bindgen crate {} in Cargo.lock",
                    installed.as_deref().unwrap_or("?"),
                    version
                ),
                WasmBindgenStatus::Ok => unreachable!(),
            };
            if install && wanted.is_some() {
                eprintln!("{problem}; installing it");
                ctx.exec.run(&install_cmd)?;
                return Ok("wasm-bindgen".into());
            }
            if ctx.exec.dry_run {
                eprintln!("[dry-run] {problem}; would need: {}", install_cmd.display());
                return Ok("wasm-bindgen".into());
            }
            bail!(
                "{problem}. Install the matching version with:\n    {}\n(or re-run with --install-tools)",
                install_cmd.display()
            )
        }
    }
}

/// Whether the installed wasm-bindgen CLI can process the project's wasm.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WasmBindgenStatus {
    /// Installed, and matches (or the project has no lock entry to compare with).
    Ok,
    /// Not installed.
    Missing,
    /// Installed with another version (wasm-bindgen refuses mismatched schemas).
    Mismatch,
}

/// Compare the locked crate version with the installed CLI version.
pub fn wasm_bindgen_status(locked: Option<&str>, installed: Option<&str>) -> WasmBindgenStatus {
    match (locked, installed) {
        (_, None) => WasmBindgenStatus::Missing,
        (Some(l), Some(i)) if l != i => WasmBindgenStatus::Mismatch,
        _ => WasmBindgenStatus::Ok,
    }
}

/// `index.html` used when the project has no `web/` directory.
pub fn default_index_html(bin: &str) -> String {
    format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1, user-scalable=no">
  <title>{bin}</title>
  <!-- Start the .wasm download with the page instead of after the JS glue has run. -->
  <link rel="modulepreload" href="./{bin}.js">
  <link rel="preload" href="./{bin}_bg.wasm" as="fetch" type="application/wasm" crossorigin>
  <style>html,body{{margin:0;height:100%;background:#000;overflow:hidden}}canvas{{display:block;width:100vw!important;height:100vh!important;touch-action:none;outline:none}}</style>
</head>
<body>
  <script type="module">import init from "./{bin}.js"; init();</script>
</body>
</html>
"#
    )
}

// ------------------------------------------------------------------------------------ android

/// Setup instructions printed when Android tooling is missing.
pub const ANDROID_SETUP: &str = "\
Android builds need:
  1. Android SDK + NDK (Android Studio > SDK Manager > SDK Tools > NDK), then
       export ANDROID_HOME=$HOME/Library/Android/sdk        # or ~/Android/Sdk on Linux
       export ANDROID_NDK_ROOT=$ANDROID_HOME/ndk/<version>
  2. Java 17+ (e.g. `brew install openjdk@17`, or the JDK bundled with Android Studio)
  3. cargo install cargo-apk --locked
  4. rustup target add aarch64-linux-android
Then: space3d build --target android [--release]  (install with `adb install dist/android/*.apk`)";

fn android(ctx: &Ctx, project: &Project, sel: &CargoSel, out: &Path) -> Result<()> {
    let Some(pkg) = project.mobile_package("cdylib") else {
        bail!(
            "no package builds a `cdylib` for Android.\n\
             Projects created by `space3d new` have `mobile/` (package `{0}-mobile`); otherwise add\n\
             [lib] crate-type = [\"lib\", \"cdylib\"] and `space3d::main!` to your library.",
            project.package().name
        );
    };
    let mut missing = Vec::new();
    if tools::cargo_apk().is_none() {
        missing.push("cargo-apk");
    }
    if tools::android_sdk().is_none() {
        missing.push("Android SDK (ANDROID_HOME)");
    }
    if tools::android_ndk().is_none() {
        missing.push("Android NDK (ANDROID_NDK_ROOT)");
    }
    if !tools::has_target(&ctx.exec, project.dir(), ANDROID_TARGET) {
        missing.push("rust target aarch64-linux-android");
    }
    if !missing.is_empty() {
        let msg = format!("missing: {}\n\n{ANDROID_SETUP}", missing.join(", "));
        if !ctx.exec.dry_run {
            bail!(msg);
        }
        eprintln!("[dry-run] {msg}");
    }
    let cmd = Cmd::cargo("apk")
        .cwd(project.dir())
        .arg("build")
        .arg_if(sel.release, "--release")
        .args(["-p", &pkg.name, "--lib", "--target", ANDROID_TARGET])
        .opt("--features", sel.features.as_deref());
    ctx.exec.run(&cmd)?;
    if !ctx.exec.dry_run {
        let apk_dir = project.target_dir.join(profile_dir(sel.release)).join("apk");
        let apks: Vec<PathBuf> = std::fs::read_dir(&apk_dir)
            .with_context(|| format!("no APKs in {}", apk_dir.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "apk"))
            .collect();
        for apk in apks {
            stage(ctx, &apk, &out.join(apk.file_name().unwrap_or_default()))?;
        }
    }
    finish(ctx, "android", out);
    Ok(())
}

// ------------------------------------------------------------------------------------ ios

fn ios(ctx: &Ctx, project: &Project, sel: &CargoSel, sim: bool, out: &Path) -> Result<()> {
    if !cfg!(target_os = "macos") && !ctx.exec.dry_run {
        bail!("iOS builds need macOS with Xcode");
    }
    let Some(pkg) = project.mobile_package("staticlib") else {
        bail!(
            "no package builds a `staticlib` for iOS.\n\
             Projects created by `space3d new` have `mobile/` (package `{0}-mobile`); otherwise add\n\
             [lib] crate-type = [\"lib\", \"staticlib\"] and `space3d::main!` to your library.",
            project.package().name
        );
    };
    let triple = if sim { IOS_SIM_TARGET } else { IOS_TARGET };
    if !tools::has_target(&ctx.exec, project.dir(), triple) {
        let msg =
            format!("the {triple} target is not installed; run:\n    rustup target add {IOS_TARGET} {IOS_SIM_TARGET}");
        if !ctx.exec.dry_run {
            bail!(msg);
        }
        eprintln!("[dry-run] {msg}");
    }
    let xcode = tools::xcode_version(&ctx.exec);
    if xcode.is_none() {
        let msg = "Xcode is not installed or not selected (C dependencies need the iOS SDK).\n\
                   Install Xcode, then: sudo xcode-select -s /Applications/Xcode.app/Contents/Developer";
        if !ctx.exec.dry_run {
            bail!(msg);
        }
        eprintln!("[dry-run] {msg}");
    }
    let cmd = Cmd::cargo("build")
        .cwd(project.dir())
        .arg_if(sel.release, "--release")
        .args(["-p", &pkg.name, "--lib", "--target", triple])
        .opt("--features", sel.features.as_deref());
    ctx.exec.run(&cmd)?;
    let lib_name = pkg.lib().map_or_else(|| pkg.name.replace('-', "_"), |l| l.name.clone());
    let staticlib = project
        .target_dir
        .join(triple)
        .join(profile_dir(sel.release))
        .join(format!("lib{lib_name}.a"));
    stage(
        ctx,
        &staticlib,
        &out.join(triple).join(staticlib.file_name().unwrap_or_default()),
    )?;

    let ios_dir = project.dir().join("ios");
    let spec = ios_dir.join("project.yml");
    let app_name = xcodegen_project_name(&spec).unwrap_or_else(|| project.package().name.clone());
    let xcodeproj = ios_dir.join(format!("{app_name}.xcodeproj"));
    let configuration = if sel.release { "Release" } else { "Debug" };
    let sdk = if sim { "iphonesimulator" } else { "iphoneos" };
    let xcodebuild = Cmd::new("xcodebuild")
        .arg("-project")
        .arg(&xcodeproj)
        .args(["-scheme", &app_name, "-configuration", configuration, "-sdk", sdk])
        .arg("-derivedDataPath")
        .arg(project.target_dir.join("xcode"))
        .args(["CODE_SIGNING_ALLOWED=NO", "build"]);
    if spec.is_file() && which("xcodegen").is_some() {
        ctx.exec.run(
            &Cmd::new("xcodegen")
                .args(["generate", "--spec"])
                .arg(&spec)
                .cwd(&ios_dir),
        )?;
    }
    if xcodeproj.exists() && xcode.is_some() {
        ctx.exec.run(&xcodebuild)?;
        let app = project
            .target_dir
            .join("xcode/Build/Products")
            .join(format!("{configuration}-{sdk}"))
            .join(format!("{app_name}.app"));
        eprintln!("app bundle: {}", app.display());
        if sim {
            let bundle_id = yaml_value(&spec, "PRODUCT_BUNDLE_IDENTIFIER").unwrap_or_else(|| "<bundle id>".into());
            eprintln!(
                "run it in the simulator:\n  open -a Simulator\n  xcrun simctl install booted '{}'\n  xcrun simctl launch booted {bundle_id}",
                app.display(),
            );
        }
    } else {
        eprintln!(
            "\nNext: create the Xcode project and build the app\n  \
             brew install xcodegen && (cd ios && xcodegen generate)   # from ios/project.yml\n  \
             {}\n\
             or open {} in Xcode (set your signing team to run on a device).",
            xcodebuild.display(),
            xcodeproj.display()
        );
    }
    finish(ctx, "ios", out);
    Ok(())
}

/// Top-level `name:` of an XcodeGen `project.yml`.
pub fn xcodegen_project_name(spec: &Path) -> Option<String> {
    let text = std::fs::read_to_string(spec).ok()?;
    text.lines()
        .find_map(|l| l.strip_prefix("name:"))
        .map(|n| n.trim().trim_matches('"').to_owned())
        .filter(|n| !n.is_empty())
}

/// First `key: value` (any indentation) in a YAML file — enough for XcodeGen specs.
pub fn yaml_value(path: &Path, key: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    let prefix = format!("{key}:");
    text.lines()
        .find_map(|l| l.trim_start().strip_prefix(prefix.as_str()).map(str::to_owned))
        .map(|v| v.trim().trim_matches('"').to_owned())
        .filter(|v| !v.is_empty())
}

// ------------------------------------------------------------------------------------ helpers

/// Copy one file into the output (creating directories).
fn stage(ctx: &Ctx, from: &Path, to: &Path) -> Result<()> {
    if ctx.exec.dry_run {
        eprintln!("[dry-run] copy {} -> {}", from.display(), to.display());
        return Ok(());
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::copy(from, to).with_context(|| format!("copying {} to {}", from.display(), to.display()))?;
    Ok(())
}

/// Copy the project's `assets/` into `out/assets`.
fn copy_assets(ctx: &Ctx, project: &Project, out: &Path) -> Result<()> {
    let assets = project.dir().join("assets");
    if assets.is_dir() {
        copy_dir(ctx, &assets, &out.join("assets"))?;
    }
    Ok(())
}

/// Recursively copy `from/*` into `to/`.
pub fn copy_dir(ctx: &Ctx, from: &Path, to: &Path) -> Result<()> {
    if ctx.exec.dry_run {
        eprintln!("[dry-run] copy {}/ -> {}/", from.display(), to.display());
        return Ok(());
    }
    copy_dir_all(from, to)
}

/// Recursively copy a directory's contents.
pub fn copy_dir_all(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from).with_context(|| format!("reading {}", from.display()))? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_all(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target).with_context(|| format!("copying {}", entry.path().display()))?;
        }
    }
    Ok(())
}

fn finish(ctx: &Ctx, what: &str, out: &Path) {
    if !ctx.exec.dry_run {
        eprintln!("{what} build ready in {}", out.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wasm_bindgen_versions_must_match() {
        use WasmBindgenStatus::*;
        assert_eq!(wasm_bindgen_status(Some("0.2.128"), Some("0.2.128")), Ok);
        assert_eq!(wasm_bindgen_status(Some("0.2.128"), Some("0.2.100")), Mismatch);
        assert_eq!(wasm_bindgen_status(Some("0.2.128"), None), Missing);
        assert_eq!(wasm_bindgen_status(None, Some("0.2.1")), Ok);
        assert_eq!(wasm_bindgen_status(None, None), Missing);
    }

    #[test]
    fn web_release_profile_overrides_the_manifest() {
        let cmd = web_release_profile(Cmd::new("cargo").arg("build"));
        let args: Vec<String> = cmd.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        for want in [
            r#"profile.release.opt-level="s""#,
            r#"profile.release.lto="fat""#,
            "profile.release.strip=true",
        ] {
            let i = args
                .iter()
                .position(|a| a == want)
                .unwrap_or_else(|| panic!("{want} missing in {args:?}"));
            assert_eq!(args[i - 1], "--config");
        }
        let opt = wasm_opt_cmd(Path::new("wasm-opt"), Path::new("a_bg.wasm")).display();
        assert!(opt.contains("-Oz --enable-bulk-memory"), "{opt}");
        assert!(opt.ends_with("a_bg.wasm -o a_bg.wasm"), "{opt}");
    }

    #[test]
    fn precompresses_what_shrinks() {
        use std::io::Read;
        let dir = tempfile::tempdir().unwrap();
        let big = "let x = 1; // the same line again and again\n".repeat(400);
        std::fs::write(dir.path().join("game.js"), &big).unwrap();
        std::fs::create_dir(dir.path().join("assets")).unwrap();
        std::fs::write(dir.path().join("assets/level.json"), &big).unwrap();
        std::fs::write(dir.path().join("tiny.js"), "x").unwrap();
        std::fs::write(dir.path().join("photo.png"), &big).unwrap();
        std::fs::write(dir.path().join("tiny.js.br"), "stale").unwrap();
        precompress_dir(dir.path()).unwrap();
        let br = std::fs::read(dir.path().join("game.js.br")).unwrap();
        assert!(br.len() < big.len() / 10);
        let mut unpacked = Vec::new();
        brotli::BrotliDecompress(&mut &br[..], &mut unpacked).unwrap();
        assert_eq!(unpacked, big.as_bytes());
        let gz = std::fs::read(dir.path().join("assets/level.json.gz")).unwrap();
        let mut text = String::new();
        flate2::read::GzDecoder::new(&gz[..]).read_to_string(&mut text).unwrap();
        assert_eq!(text, big);
        // Too small to gain, not compressible, and stale copies removed.
        assert!(!dir.path().join("tiny.js.gz").exists());
        assert!(!dir.path().join("tiny.js.br").exists());
        assert!(!dir.path().join("photo.png.br").exists());
        // Running again keeps them current (no `.br.br`).
        precompress_dir(dir.path()).unwrap();
        assert!(!dir.path().join("game.js.br.br").exists());
        assert_eq!(sha256_hex(b"abc").len(), 64);
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn default_page_loads_the_bundle() {
        let html = default_index_html("my_game");
        assert!(html.contains(r#"import init from "./my_game.js""#));
        assert!(html.contains(r#"<link rel="preload" href="./my_game_bg.wasm" as="fetch""#));
        assert!(html.starts_with("<!doctype html>"));
    }

    #[test]
    fn xcodegen_name() {
        let dir = tempfile::tempdir().unwrap();
        let spec = dir.path().join("project.yml");
        std::fs::write(
            &spec,
            "# comment\nname: my_game\noptions:\n  x: 1\n    PRODUCT_BUNDLE_IDENTIFIER: com.example.my-game\n",
        )
        .unwrap();
        assert_eq!(xcodegen_project_name(&spec).as_deref(), Some("my_game"));
        assert_eq!(
            yaml_value(&spec, "PRODUCT_BUNDLE_IDENTIFIER").as_deref(),
            Some("com.example.my-game")
        );
        assert_eq!(xcodegen_project_name(&dir.path().join("missing.yml")), None);
    }

    #[test]
    fn copies_directories() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("web");
        std::fs::create_dir_all(src.join("img")).unwrap();
        std::fs::write(src.join("index.html"), "hi").unwrap();
        std::fs::write(src.join("img/a.png"), [1, 2, 3]).unwrap();
        let dst = dir.path().join("dist");
        copy_dir_all(&src, &dst).unwrap();
        assert_eq!(std::fs::read(dst.join("img/a.png")).unwrap(), [1, 2, 3]);
        assert_eq!(exe_name("x").trim_end_matches(".exe"), "x");
    }
}
