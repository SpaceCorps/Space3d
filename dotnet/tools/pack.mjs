// node tools/pack.mjs web|native|player <system>|sums: puts what tools/bundle.sh built into artifacts/bundle. Run that one.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import path from "node:path";
import { tarZst, zip } from "./archive.mjs";
import { SYSTEMS } from "./player.mjs";
import { HASH } from "../web/wire.g.js";
import { artifacts, bundleId, dotnet, filesIn, references, root } from "./parts.mjs";

const out = path.join(artifacts, "bundle");
mkdirSync(out, { recursive: true });
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const ask = (program, ...args) => execFileSync(program, args, { cwd: root, encoding: "utf8", windowsHide: true }).trim();
const text = (file) => Buffer.from(readFileSync(file, "utf8").replaceAll("\r\n", "\n"));

const files = {};
const either = (file) => (file.endsWith(".xml") ? text(file) : readFileSync(file)); // .NET ends the lines as the system does
const add = (to, from, names = filesIn(from), read = either) => {
  for (const name of names) files[to + name] = read(path.join(from, name));
};

/** `bundle.json`: what these files are, and what they fit together with. */
function describe(extra = {}) {
  const version = readFileSync(path.join(root, "../Cargo.toml"), "utf8").match(/\[workspace\.package\]\s+version = "(.+?)"/)[1];
  const runtime = ask(dotnet, "msbuild", "src/Space3d.Browser", "-getProperty:BundledNETCoreAppPackageVersion");
  return Buffer.from(`${JSON.stringify({
    version, // of the engine and of Space3d.dll
    layout: HASH, // parts with different ones do not play together
    commit: ask("git", "-c", "safe.directory=*", "rev-parse", "HEAD"),
    dotnet: { framework: "net11.0", runtime, sdk: ask(dotnet, "--version") },
    ...extra,
    files: Object.fromEntries(Object.entries(files).sort().map(([name, bytes]) => [name, { size: bytes.length, sha256: sha256(bytes) }])),
  }, null, 2)}\n`);
}

function write(name, bytes) {
  writeFileSync(path.join(out, name), bytes);
  console.log(`${name}: ${bytes.length} bytes, ${Object.keys(files).length} files, sha256 ${sha256(bytes)}`);
}

const parts = {
  web() {
    add("page/", path.join(root, "web"), undefined, text);
    add("page/", path.join(artifacts, "engine"));
    add("page/_framework/", path.join(artifacts, "dotnet/publish/Space3d.Browser/release/wwwroot/_framework"));
    add("references/", references);
    add("", path.join(root, "tools/bundle"), ["game.props"], text);
    // The page and its games say which library they are made for, and one is not played by the other.
    files["page/bundle.json"] = Buffer.from(`${JSON.stringify({ id: bundleId() })}\n`);
    files["game.props"] = Buffer.from(files["game.props"].toString("utf8").replace("@BUNDLE@", bundleId()));
    const template = path.join(root, "templates/basic");
    const own = filesIn(template).filter((name) => !/(^|\/)(bin|obj|space3d)\//.test(name));
    add("template/", template, own, (file) => (file.endsWith(".wav") ? readFileSync(file) : text(file)));
    add("", path.join(root, ".."), ["LICENSE", "NOTICE"], text);
    const packages = ask(dotnet, "nuget", "locals", "global-packages", "--list").replace(/^global-packages: /, "");
    const runtime = path.join(packages, "microsoft.netcore.app.runtime.mono.browser-wasm");
    const used = ask(dotnet, "msbuild", "src/Space3d.Browser", "-getProperty:BundledNETCoreAppPackageVersion");
    for (const name of ["LICENSE.TXT", "THIRD-PARTY-NOTICES.TXT"]) files[`licenses/dotnet/${name}`] = text(path.join(runtime, used, name));
    const built = { rustc: ask("rustc", "--version"), wasmBindgen: ask("wasm-bindgen", "--version"), wasmOpt: ask("wasm-opt", "--version"), node: process.version };
    files["bundle.json"] = describe({ built });
    write("space3d-dotnet-web.tar.zst", tarZst(files));
  },
  native() {
    const system = `${{ win32: "win", darwin: "osx" }[process.platform] ?? process.platform}-${process.arch}`;
    add("native/", path.join(artifacts, "native"));
    add("native/", path.join(artifacts, "dotnet/bin/Space3d.Testing/release"), ["Space3d.dll", "Space3d.xml", "Space3d.Testing.dll", "Space3d.Testing.xml"]);
    add("native/", path.join(root, "tools/bundle"), ["test.props"], text);
    add("native/", path.join(root, ".."), ["LICENSE", "NOTICE"], text);
    files["native/bundle.json"] = describe({ system, built: { rustc: ask("rustc", "--version"), node: process.version } });
    write(`space3d-dotnet-${system}.zip`, zip(files));
  },
  player() {
    const system = process.argv[3];
    const { exe } = SYSTEMS[system] ?? {};
    const made = path.join(artifacts, "player", system ?? "");
    if (exe === undefined || !existsSync(made)) throw new Error("usage: node tools/pack.mjs player <system>, after tools/player.mjs <system>");
    const id = JSON.parse(readFileSync(path.join(made, "bundle.json"), "utf8")).id;
    add(`player/${system}/`, made);
    add(`player/${system}/`, path.join(root, ".."), ["LICENSE", "NOTICE"], text);
    // .NET itself is in the player, with its own terms.
    const packages = ask(dotnet, "nuget", "locals", "global-packages", "--list").replace(/^global-packages: /, "");
    const runtime = path.join(packages, `microsoft.netcore.app.runtime.${system}`);
    const used = ask(dotnet, "msbuild", "src/Space3d.Player", "-getProperty:BundledNETCoreAppPackageVersion");
    for (const name of ["LICENSE.TXT", "THIRD-PARTY-NOTICES.TXT"]) files[`player/${system}/licenses/dotnet/${name}`] = text(path.join(runtime, used, name));
    delete files[`player/${system}/bundle.json`];
    files[`player/${system}/bundle.json`] = describe({ id, system });
    write(`space3d-dotnet-player-${system}.zip`, zip(files, new Set([`player/${system}/Space3d.Player`])));
  },
  sums() {
    const packed = readdirSync(out).filter((name) => /\.(zip|zst)$/.test(name)).sort();
    const lines = packed.map((name) => `${sha256(readFileSync(path.join(out, name)))}  ${name}\n`).join("");
    // Not plain SHA256SUMS: a release of the engine has a file of that name already, for its CLI.
    writeFileSync(path.join(out, "space3d-dotnet-SHA256SUMS"), lines);
    console.log(lines);
  },
};
const wanted = parts[process.argv[2]];
if (!wanted || !existsSync(artifacts)) throw new Error("usage: node tools/pack.mjs web|native|player <system>|sums, after tools/bundle.sh built the parts");
wanted();
