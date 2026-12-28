import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { loadChrome, page, site } from "./lib/render.mjs";
import { downloads } from "../src/downloads.mjs";

// A working snapshot for offline builds, API rate limits and browsers without JS.
const tag = "v0.3.0";
const names = [
  "SHA256SUMS",
  "space3d-dotnet-SHA256SUMS",
  "space3d-dotnet-web.tar.zst",
  "space3d-dotnet-linux-x64.zip",
  "space3d-dotnet-player-linux-x64.zip",
  "space3d-dotnet-server-linux-x64.zip",
  "space3d-dotnet-player-win-x64-signed.zip",
  "space3d-dotnet-server-win-x64-signed.zip",
  "space3d-dotnet-starter-win-x64-signed.zip",
  "space3d-dotnet-win-x64-signed.zip",
];
for (const arch of ["x86_64", "aarch64"]) {
  const cli = `space3d-${tag}-${arch}`;
  names.push(cli + "-unknown-linux-gnu.tar.gz", cli + "-pc-windows-msvc-signed.zip");
}
names.push(...names.filter((n) => n.endsWith("-signed.zip")).map((n) => n + ".sha256"));

const dir = join(site, "downloads");
mkdirSync(dir, { recursive: true });
writeFileSync(
  join(dir, "index.html"),
  page(loadChrome({ docs: false }), {
    title: "Download Space3d — Rust and .NET",
    desc: "Download the Space3d game engine and development tools for Rust and .NET.",
    head: '<link rel="stylesheet" href="/src/downloads.css"><script type="module" src="/src/download-page.js"></script>',
    mainClass: "downloads wrap",
    current: "/downloads/",
    inner: `<div id="downloads">${downloads({ tag, names })}</div><script type="application/json" id="snapshot">${JSON.stringify({ tag, names })}</script>`,
  }),
);
