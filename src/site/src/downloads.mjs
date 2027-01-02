const repo = "https://github.com/SpaceCorps/Space3d";
const platforms = [
  ["Windows", "pc-windows-msvc", "win"],
  ["macOS", "apple-darwin", "osx"],
  ["Linux", "unknown-linux-gnu", "linux"],
];
const architectures = ["x64", "arm64"];
const desktops = platforms.flatMap(([os, , prefix]) =>
  architectures.map((arch) => [os, `${prefix}-${arch}`, arch === "x64" ? "x64" : "ARM64"]),
);
const cpuLabel = (os, cpu) =>
  os === "macOS" ? (cpu === "ARM64" ? "Apple silicon" : "Intel") : cpu;
const arrow =
  '<svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4"/></svg>';

// Only construct links to known Space3d artifacts. Never render remote markup or URLs.
export function releaseData({ tag_name: tag, assets, draft, prerelease }) {
  if (
    draft ||
    prerelease ||
    typeof tag !== "string" ||
    !/^v\d+\.\d+\.\d+$/.test(tag) ||
    !Array.isArray(assets)
  )
    return null;
  const names = assets.filter((a) => a.state === "uploaded" && a.size > 0).map((a) => a.name);
  return { tag, names };
}

// Only promote a new runtime after both languages have the signed Windows
// package and checksums. CLI and other platform uploads can arrive separately.
export function publishedRelease(snapshot, release) {
  // A stale or incomplete API response must not roll back the published page.
  if (!release || release.tag.localeCompare(snapshot.tag, "en", { numeric: true }) < 0)
    return snapshot;
  if (release.tag === snapshot.tag && !snapshot.names.every((name) => release.names.includes(name)))
    return snapshot;
  const [major, minor] = release.tag.slice(1).split(".").map(Number);
  if (major > 0 || minor >= 4) {
    const ready = ["runtime", "dotnet"].every((part) => {
      const file = `space3d-${part}-win-x64-signed.zip`;
      return release.names.includes(file) && release.names.includes(file + ".sha256");
    });
    return ready ? release : snapshot;
  }
  return release.tag === snapshot.tag ? release : snapshot;
}

export function desktop(ua, hints = {}) {
  if (/Android|iPhone|iPad|Mobile/i.test(ua) || hints.bitness === "32") return null;
  const os = /Windows/.test(ua)
    ? "Windows"
    : /Macintosh/.test(ua)
      ? "macOS"
      : /Linux/.test(ua)
        ? "Linux"
        : null;
  if (!os) return null;
  // Safari reports Intel on Apple Silicon. Keep both choices when the CPU is unknown.
  const arm = hints.architecture === "arm" || /aarch64|arm64/i.test(ua);
  const x64 = hints.architecture === "x86" || (os !== "macOS" && /x86_64|Win64|x64/i.test(ua));
  return { os, cpu: arm ? "ARM64" : x64 ? "x64" : null };
}

export function downloads({ tag, names }, device) {
  const available = new Set(names);
  const url = (name) => repo + "/releases/download/" + tag + "/" + name;
  const notes = repo + "/releases/tag/" + tag;
  const docs = repo + "/blob/" + tag + "/src/dotnet/README.md";
  const signed = (name) => name.replace(/\.zip$/, "-signed.zip");
  const file = (os, name) => (os === "Windows" ? signed(name) : name);
  const link = (name, label, title, primary = false) =>
    `<a class="btn${primary ? "" : " o sm"}" href="${url(name)}" aria-label="${title}">${arrow}${label}</a>`;
  let recommended = "";
  let hasCli = false;
  const cli = platforms
    .map(([os, triple]) => {
      const choices = [
        ["x86_64", "x64"],
        ["aarch64", "ARM64"],
      ]
        .map(([arch, cpu]) => {
          const ext = os === "Windows" ? "zip" : "tar.gz";
          const name = file(os, `space3d-${tag}-${arch}-${triple}.${ext}`);
          if (!available.has(name)) return "";
          hasCli = true;
          const title = `Download Space3d CLI for ${os} ${cpu}`;
          if (device?.os === os && device.cpu === cpu)
            recommended = link(name, `CLI for ${os} · ${cpu}`, title, true);
          return link(name, cpuLabel(os, cpu), title);
        })
        .join("");
      const detail = os === "Windows" ? "Signed CLI" : os === "macOS" ? "tar.gz" : "GNU · tar.gz";
      return `<div class="dl-platform"><h3>${os}</h3><span>${choices ? detail : "Build from source"}</span>
      <div class="dl-actions">${choices || '<a href="' + notes + '">Install with Cargo ↗</a>'}</div></div>`;
    })
    .join("");

  const runtime = platforms
    .map(([os, , prefix]) => {
      const choices = architectures
        .map((arch) => {
          const cpu = arch === "x64" ? "x64" : "ARM64";
          const name = file(os, `space3d-runtime-${prefix}-${arch}.zip`);
          if (!available.has(name) || (os === "Windows" && !available.has(name + ".sha256")))
            return "";
          const title = `Download the runtime and Rust SDK for ${os} ${cpu}`;
          if (device?.os === os && device.cpu === cpu)
            recommended = link(name, `Rust SDK for ${os} · ${cpu}`, title, true);
          return link(name, cpuLabel(os, cpu), title);
        })
        .join("");
      if (!choices) return "";
      return `<div class="dl-row"><h3>${os} <span>${os === "Windows" ? "Signed DLL" : "ZIP"}</span></h3><div class="dl-actions">${choices}</div></div>`;
    })
    .join("");

  const starters = [];
  const rows = desktops
    .map(([os, rid, arch]) => {
      const apps = [
        ["starter-", "Starter kit"],
        ["", "Test SDK"],
        ["player-", "Player"],
        ["server-", "Server"],
      ]
        .map(([part, label]) => {
          const name = file(os, `space3d-dotnet-${part}${rid}.zip`);
          if (!available.has(name)) return "";
          const starter = part === "starter-";
          if (starter) {
            if (!available.has(name + ".sha256")) return "";
            starters.push(rid);
          }
          return link(name, label, `Download .NET ${label} for ${rid}`, starter);
        })
        .join("");
      if (!apps) return "";
      const cpu = cpuLabel(os, arch);
      const preview =
        tag === "v0.4.0" && rid === "osx-arm64" && starters.includes(rid)
          ? "<p><strong>Apple silicon development preview.</strong> We cross-compiled the player and server against native libraries built on a Mac. We haven’t tested this starter on macOS yet.</p>"
          : "";
      return `<div class="dl-row"><h3>${os} <span>${cpu}${os === "Windows" ? " · Signed" : ""}</span></h3><div class="dl-actions">${apps}</div></div>${preview}`;
    })
    .join("");
  const other = [
    ["web.tar.zst", "Web"],
    ["android.zip", "Android"],
    ["ios.zip", "iOS"],
  ]
    .map(([suffix, label]) => {
      const name = "space3d-dotnet-" + suffix;
      return available.has(name) ? link(name, label, "Download .NET for " + label) : "";
    })
    .join("");
  const verification = architectures.flatMap((arch) => {
    const base = `space3d-runtime-win-${arch}-signed`;
    const catalog = base + ".cat";
    return available.has(base + ".zip") &&
      available.has(base + ".zip.sha256") &&
      available.has(catalog) &&
      available.has(catalog + ".sha256")
      ? [catalog, catalog + ".sha256"]
      : [];
  });
  const sums = names.filter(
    (n) =>
      typeof n === "string" &&
      n.endsWith(".sha256") &&
      available.has(n.slice(0, -7)) &&
      (/^space3d-v\d+\.\d+\.\d+-(x86_64|aarch64)-pc-windows-msvc-signed\.zip\.sha256$/.test(n) ||
        /^space3d-v\d+\.\d+\.\d+-(x86_64|aarch64)-(unknown-linux-gnu|apple-darwin)\.tar\.gz\.sha256$/.test(
          n,
        ) ||
        /^space3d-runtime-(win-(x64|arm64)-signed|(osx|linux)-(x64|arm64))\.zip\.sha256$/.test(n) ||
        /^space3d-dotnet-(web\.tar\.zst|android\.zip|ios\.zip)\.sha256$/.test(n) ||
        /^space3d-dotnet-(starter-|player-|server-)?(win-(x64|arm64)-signed|(linux|osx)-(x64|arm64))\.zip\.sha256$/.test(
          n,
        )),
  );
  return `<header class="dl-banner">
    <a class="dl-release" href="${notes}">${tag} &nbsp; / &nbsp; Release notes ↗</a>
    <h1>Download Space3d</h1>
    <p>${runtime ? "One native runtime for Rust and C#." : "Build a game in Rust or C#."}</p>
    ${recommended || '<a class="btn" href="#rust">Choose your platform ↓</a>'}
    <a class="dl-skip" href="#dotnet">.NET downloads ↓</a>
  </header>
  <section id="rust"><h2>Native Rust</h2>
    ${
      runtime
        ? `<p>Get the optimized engine and Rust SDK together. <a href="${notes}">Release and getting started ↗</a> · <a href="/blog/first-runtime-game/">0.4.0 worked example ↗</a> · <a href="/blog/space3d-unified-runtime/">How the runtime works ↗</a> · <a href="/blog/first-runtime-game/#enable-dlss-super-resolution-in-a-native-rust-game">Enable DLSS ↗</a></p>
    ${runtime}`
        : ""
    }
    ${
      hasCli
        ? `${runtime ? '<h3 class="dl-tools">Command-line tools</h3>' : ""}
    <p>Unpack the CLI, add it to your PATH and run <code>space3d doctor</code> to check your Rust setup. <a href="/cli/">CLI guide ↗</a></p>
    <div class="dl-platforms">${cli}</div>`
        : ""
    }
    <p><a href="/blog/rust-gameplay-build-time/">Measuring a Rust gameplay edit ↗</a>${runtime ? "" : ' · <a href="/blog/space3d-unified-runtime/">Inside the Unified Runtime design ↗</a>'}</p>
  </section>
  <section id="dotnet"><h2>.NET wrapper <span class="tag">Preview</span></h2>
    <p>Install the .NET 11 SDK to build C# games with the Rust engine. ${starters.length ? "Each starter kit includes Gem Hunt, the desktop player, a multiplayer server and tests. Keep the references, player and server from the same kit together." : "Choose the source archive or a prebuilt bundle for your platform."} <a href="${docs}">C# setup ↗</a></p>
    ${rows}
    ${
      starters.length
        ? `<p>Extract the entire starter kit.${starters.some((rid) => rid.startsWith("linux-")) ? " On Linux, use <code>unzip</code> to preserve executable permissions." : ""} Run these commands in the folder with <code>Game.csproj</code>.</p>
    <pre>dotnet build -c Release
dotnet run --project tests -c Release</pre>`
        : ""
    }
    ${other ? '<div class="dl-row"><h3>Web &amp; mobile</h3><div class="dl-actions">' + other + "</div></div>" : ""}
    <div class="dl-row"><h3>Source <span>All platforms</span></h3><a class="btn o sm" href="${repo}/archive/refs/tags/${tag}.zip">${arrow}Engine &amp; wrapper</a></div>
    <p>${available.has("space3d-dotnet-web.tar.zst") ? "For browser games, use Web and its matching bundles. Desktop starter kits have their own references." : "Use bundles from the same release."} <a href="${notes}">See all available files ↗</a></p>
  </section>
  <details class="dl-verify"><summary>Signatures and SHA-256 checksums</summary>
    <p>Windows downloads on this page include binaries signed by SpaceCorps Technology AB. Check the publisher in the file’s Digital Signatures tab. Compare each archive’s SHA-256 hash with its matching checksum. For Windows, use the .sha256 file for the exact signed archive.</p>
    ${[...verification, ...sums, "SHA256SUMS", "space3d-dotnet-SHA256SUMS"]
      .filter((n) => available.has(n))
      .map((n) => `<a href="${url(n)}">${n}</a>`)
      .join("")}
  </details>`;
}
