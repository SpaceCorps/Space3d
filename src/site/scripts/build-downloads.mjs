import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { loadChrome, page, site } from "./lib/render.mjs";
import { downloads } from "../src/downloads.mjs";

// A working snapshot for offline builds, API rate limits and browsers without JS.
const tag = "v0.4.0";
const names = [
  "SHA256SUMS",
  "space3d-dotnet-android.zip",
  "space3d-dotnet-android.zip.sha256",
  "space3d-dotnet-player-win-x64-signed.zip",
  "space3d-dotnet-player-win-x64-signed.zip.sha256",
  "space3d-dotnet-server-win-x64-signed.zip",
  "space3d-dotnet-server-win-x64-signed.zip.sha256",
  "space3d-dotnet-starter-linux-x64.zip",
  "space3d-dotnet-starter-linux-x64.zip.sha256",
  "space3d-dotnet-starter-osx-arm64.zip",
  "space3d-dotnet-starter-osx-arm64.zip.sha256",
  "space3d-dotnet-starter-win-x64-signed.zip",
  "space3d-dotnet-starter-win-x64-signed.zip.sha256",
  "space3d-dotnet-web.tar.zst",
  "space3d-dotnet-web.tar.zst.sha256",
  "space3d-dotnet-win-x64-signed.zip",
  "space3d-dotnet-win-x64-signed.zip.sha256",
  "space3d-runtime-linux-x64.zip",
  "space3d-runtime-linux-x64.zip.sha256",
  "space3d-runtime-osx-arm64.zip",
  "space3d-runtime-osx-arm64.zip.sha256",
  "space3d-runtime-win-x64-signed.cat",
  "space3d-runtime-win-x64-signed.cat.sha256",
  "space3d-runtime-win-x64-signed.zip",
  "space3d-runtime-win-x64-signed.zip.sha256",
  "space3d-v0.4.0-aarch64-apple-darwin.tar.gz",
  "space3d-v0.4.0-aarch64-apple-darwin.tar.gz.sha256",
  "space3d-v0.4.0-aarch64-pc-windows-msvc-signed.zip",
  "space3d-v0.4.0-aarch64-pc-windows-msvc-signed.zip.sha256",
  "space3d-v0.4.0-aarch64-unknown-linux-gnu.tar.gz",
  "space3d-v0.4.0-aarch64-unknown-linux-gnu.tar.gz.sha256",
  "space3d-v0.4.0-x86_64-pc-windows-msvc-signed.zip",
  "space3d-v0.4.0-x86_64-pc-windows-msvc-signed.zip.sha256",
  "space3d-v0.4.0-x86_64-unknown-linux-gnu.tar.gz",
  "space3d-v0.4.0-x86_64-unknown-linux-gnu.tar.gz.sha256",
];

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
