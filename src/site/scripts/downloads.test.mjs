import test from "node:test";
import assert from "node:assert/strict";
import { desktop, downloads, publishedRelease, releaseData } from "../src/downloads.mjs";

const tag = "v0.3.0";
const win = "space3d-v0.3.0-aarch64-pc-windows-msvc-signed.zip";
const mac = "space3d-v0.3.0-aarch64-apple-darwin.tar.gz";
const linux = "space3d-v0.3.0-x86_64-unknown-linux-gnu.tar.gz";
const sdk = "space3d-dotnet-win-x64-signed.zip";

test("the recommended CLI matches the detected platform and CPU", () => {
  for (const [ua, hints, file] of [
    ["Windows Win64 x64", { architecture: "arm", bitness: "64" }, win],
    ["Macintosh Intel", { architecture: "arm" }, mac],
    ["Linux x86_64", {}, linux],
  ]) {
    const html = downloads({ tag, names: [win, mac, linux] }, desktop(ua, hints));
    assert.ok(
      html.includes(
        'class="btn" href="https://github.com/SpaceCorps/Space3d/releases/download/' +
          tag +
          "/" +
          file +
          '"',
      ),
    );
  }
});

test("mobile and ambiguous Apple devices get the platform picker", () => {
  for (const ua of ["Macintosh Intel", "Macintosh Mobile", "Linux Android", "iPhone", ""]) {
    assert.match(downloads({ tag, names: [mac, linux] }, desktop(ua)), /Choose your platform/);
  }
});

test("partial builds only advertise published files and never mislabel unsigned Windows downloads", () => {
  const html = downloads({
    tag,
    names: [
      win,
      sdk,
      sdk + ".sha256",
      "space3d-dotnet-player-win-x64.zip",
      "space3d-dotnet-linux-x64.zip",
      "space3d-dotnet-web.tar.zst",
    ],
  });
  assert.ok(html.indexOf("Native Rust") < html.indexOf(".NET wrapper"));
  for (const name of [
    win,
    sdk,
    sdk + ".sha256",
    "space3d-dotnet-linux-x64.zip",
    "space3d-dotnet-web.tar.zst",
  ])
    assert.ok(html.includes("/" + name + '"'));
  assert.doesNotMatch(html, /apple-darwin|dotnet-player-|android.zip/);
});

test("a signed starter kit is a direct download even before hosted bundles arrive", () => {
  const name = "space3d-dotnet-starter-win-x64-signed.zip";
  const html = downloads({ tag, names: [name, name + ".sha256"] });
  assert.match(html, /Starter kit/);
  assert.ok(html.includes("download/v0.3.0/" + name + '"'));
  assert.ok(html.includes(name + ".sha256"));
});

test("reject unsafe releases and ignore API URLs and incomplete uploads", () => {
  const release = {
    tag_name: tag,
    assets: [
      { name: sdk, size: 10, state: "uploaded", browser_download_url: "https://example.org" },
      { name: win, size: 0, state: "uploaded" },
      { name: mac, size: 10, state: "starter" },
      { name: '"><script>', size: 10, state: "uploaded" },
    ],
  };
  for (const bad of [{ draft: true }, { prerelease: true }, { tag_name: 'v0.3.0"><script>' }]) {
    assert.equal(releaseData({ ...release, ...bad }), null);
  }
  const html = downloads(releaseData(release));
  assert.doesNotMatch(html, /example.org|<script>|msvc|apple-darwin/);
  assert.ok(html.includes(sdk));
});

const runtime = "space3d-runtime-win-x64-signed.zip";
const pair = [runtime, runtime + ".sha256", sdk, sdk + ".sha256"];
test("the release switches atomically without waiting for old CLI names", () => {
  const snapshot = { tag, names: [win, linux, sdk] };
  const next = { tag: "v0.4.0", names: pair };
  for (const missing of pair) {
    const partial = { ...next, names: pair.filter((name) => name !== missing) };
    assert.equal(publishedRelease(snapshot, partial), snapshot);
  }
  assert.equal(publishedRelease(snapshot, null), snapshot);
  assert.equal(publishedRelease(snapshot, next), next);
  const html = downloads(next);
  assert.match(html, /Native Rust[\s\S]*Rust SDK[\s\S]*\.NET wrapper/);
  assert.doesNotMatch(html, /v0\.3\.0|Unpack the CLI|apple-darwin/);
  for (const name of pair) assert.ok(html.includes("download/v0.4.0/" + name + '"'));
});

test("stale or partial API data cannot replace the published downloads", () => {
  const arm = "space3d-runtime-win-arm64-signed.zip";
  const snapshot = { tag: "v0.5.0", names: [...pair, arm, arm + ".sha256"] };
  assert.equal(publishedRelease(snapshot, { tag: "v0.4.0", names: pair }), snapshot);
  assert.equal(publishedRelease(snapshot, { tag: snapshot.tag, names: pair }), snapshot);
  const next = { ...snapshot, tag: "v0.10.0" };
  assert.equal(publishedRelease(snapshot, next), next);
});

test("matching runtime takes precedence over CLI, without guessing CPU or signing", () => {
  const names = [
    ...pair,
    "space3d-runtime-win-arm64.zip",
    "space3d-runtime-linux-x64.zip",
    "space3d-runtime-osx-arm64.zip",
    "space3d-v0.4.0-x86_64-pc-windows-msvc-signed.zip",
  ];
  for (const [ua, file] of [
    ["Windows Win64 x64", runtime],
    ["Linux x86_64", names[5]],
    ["Macintosh arm64", names[6]],
  ]) {
    const html = downloads({ tag: "v0.4.0", names }, desktop(ua));
    assert.ok(
      html.includes(
        `class="btn" href="https://github.com/SpaceCorps/Space3d/releases/download/v0.4.0/${file}"`,
      ),
    );
    assert.ok(html.includes(names[7]));
    assert.ok(!html.includes(names[4]));
  }
  const html = downloads({ tag: "v0.4.0", names }, desktop("Macintosh Intel"));
  assert.match(html, /Choose your platform/);
});

test("the Windows catalog and checksum belong to the same runtime", () => {
  const cat = "space3d-runtime-win-x64-signed.cat";
  const sum = cat + ".sha256";
  for (const names of [
    [cat, sum],
    [...pair, cat],
    [...pair, sum],
  ]) {
    assert.ok(!downloads({ tag: "v0.4.0", names }).includes(cat));
  }
  const html = downloads({ tag: "v0.4.0", names: [...pair, cat, sum] });
  for (const name of [cat, sum]) assert.ok(html.includes("download/v0.4.0/" + name + '"'));
});

test("Linux SDK and Unix CLI checksums are linked only for uploaded archives", () => {
  const zip = "space3d-runtime-linux-x64.zip";
  const names = [zip, linux, mac];
  const checksums = names.map((name) => name + ".sha256");
  const ready = downloads({ tag, names: [...names, ...checksums] }, desktop("Linux x86_64"));
  const partial = downloads({ tag, names: checksums });
  for (const name of checksums) {
    assert.ok(ready.includes("download/" + tag + "/" + name + '"'));
    assert.ok(!partial.includes(name));
  }
  assert.ok(
    ready.includes(
      'class="btn" href="https://github.com/SpaceCorps/Space3d/releases/download/' +
        tag +
        "/" +
        zip +
        '"',
    ),
  );
});

test("desktop starter kits need matching checksums and only Windows is signed", () => {
  const winKit = "space3d-dotnet-starter-win-x64-signed.zip";
  const linuxKit = "space3d-dotnet-starter-linux-x64.zip";
  const kits = [winKit, linuxKit];
  const html = downloads({
    tag: "v0.4.0",
    names: kits.flatMap((name) => [name, name + ".sha256"]),
  });
  for (const name of kits) {
    assert.ok(html.includes("/" + name + '"'));
    assert.ok(html.includes("/" + name + '.sha256"'));
  }
  assert.match(html, /Windows <span>x64 · Signed<\/span>/);
  assert.match(html, /Linux <span>x64<\/span>/);
  assert.match(html, /unzip/);
  assert.match(html, /dotnet run --project tests/);
  const partial = downloads({ tag: "v0.4.0", names: [...kits, winKit + ".sha256"] });
  assert.doesNotMatch(partial, /starter-linux|unzip/);
  assert.match(partial, /Gem Hunt/);
});

test("offer the ARM64 CLI without implying Intel Mac support", () => {
  const names = [win, mac, linux.replace("x86_64", "aarch64")];
  for (const [ua, name] of [
    ["Windows arm64", win],
    ["Macintosh arm64", mac],
    ["Linux aarch64", names[2]],
  ]) {
    const html = downloads({ tag, names }, desktop(ua));
    assert.ok(
      html.includes(
        `class="btn" href="https://github.com/SpaceCorps/Space3d/releases/download/${tag}/${name}"`,
      ),
    );
    assert.match(html, /CLI for (Windows|macOS|Linux) · ARM64/);
    assert.match(html, />Apple silicon<\/a>/);
    assert.doesNotMatch(html, /x86_64-apple-darwin/);
  }
  const intel = mac.replace("aarch64", "x86_64");
  const ready = downloads(
    { tag, names: [...names, intel] },
    desktop("Macintosh Intel", { architecture: "x86" }),
  );
  assert.ok(
    ready.includes(
      `class="btn" href="https://github.com/SpaceCorps/Space3d/releases/download/${tag}/${intel}"`,
    ),
  );
});

test("Apple silicon Rust SDK is independent of the .NET starter upload", () => {
  const zip = "space3d-runtime-osx-arm64.zip";
  const kit = "space3d-dotnet-starter-osx-arm64.zip";
  const release = { tag: "v0.4.0", names: [...pair, zip, zip + ".sha256"] };
  const chooser = downloads(release, desktop("Macintosh Intel"));
  assert.match(chooser, /Choose your platform/);
  assert.ok(
    chooser.includes(
      "/" + zip + '" aria-label="Download the runtime and Rust SDK for macOS ARM64"',
    ),
  );
  assert.ok(chooser.includes("/" + zip + '.sha256"'));
  assert.match(chooser, />Apple silicon</);
  assert.ok(!chooser.includes(kit));
  assert.doesNotMatch(chooser, /runtime-osx-x64/);
  const ready = publishedRelease(release, {
    ...release,
    names: [...release.names, kit, kit + ".sha256"],
  });
  const html = downloads(ready, desktop("Macintosh Intel", { architecture: "arm", bitness: "64" }));
  assert.match(html, /Rust SDK for macOS · ARM64/);
  assert.ok(html.includes("/" + kit + '"'));
  assert.ok(html.includes("/" + kit + '.sha256"'));
  assert.match(html, /Apple silicon development preview/);
  assert.match(html, /cross-compiled the player and server/);
  assert.match(html, /haven’t tested this starter on macOS/);
  for (const names of [
    release.names,
    [...release.names, kit],
    [...release.names, kit + ".sha256"],
  ]) {
    const partial = downloads({ ...release, names });
    assert.ok(!partial.includes(kit));
    assert.doesNotMatch(partial, /Apple silicon development preview/);
  }
  assert.doesNotMatch(downloads({ ...ready, tag: "v0.4.1" }), /Apple silicon development preview/);
});

test("web and mobile checksums only appear with a published archive", () => {
  const names = ["web.tar.zst", "android.zip", "ios.zip"].map(
    (suffix) => "space3d-dotnet-" + suffix,
  );
  const sums = names.map((name) => name + ".sha256");
  const release = { tag: "v0.4.0", names: [...names, ...sums] };
  const html = downloads(release);
  const partial = downloads({ ...release, names: sums });
  for (const name of names) {
    assert.ok(html.includes("/" + name + '"'));
    assert.ok(html.includes("/" + name + '.sha256"'));
    assert.ok(!partial.includes(name));
  }
});

test("six desktop targets each get a Rust SDK and matching .NET downloads", () => {
  const names = [];
  const targets = [];
  for (const [os, prefix] of [
    ["Windows", "win"],
    ["macOS", "osx"],
    ["Linux", "linux"],
  ]) {
    for (const arch of ["x64", "arm64"]) {
      const rid = `${prefix}-${arch}`;
      const suffix = rid + (os === "Windows" ? "-signed" : "");
      const cpu = arch === "arm64" ? "ARM64" : "x64";
      targets.push({ os, cpu, rid, suffix });
      for (const part of ["runtime", "dotnet", "dotnet-starter", "dotnet-player", "dotnet-server"])
        names.push(`space3d-${part}-${suffix}.zip`);
      if (os === "Windows") names.push(`space3d-runtime-${suffix}.cat`);
    }
  }
  const release = { tag: "v0.4.1", names: names.flatMap((name) => [name, name + ".sha256"]) };
  const page = downloads(release);
  for (const name of release.names) assert.ok(page.includes("/" + name + '"'), name);
  assert.equal(page.match(/Download the runtime and Rust SDK/g).length, 6);
  assert.equal(page.match(/Download .NET Starter kit/g).length, 6);
  for (const { os, cpu, rid, suffix } of targets) {
    assert.ok(page.includes(`Download .NET Starter kit for ${rid}"`));
    const recommended = downloads(release, { os, cpu });
    assert.ok(
      recommended.includes(
        `runtime-${suffix}.zip" aria-label="Download the runtime and Rust SDK for ${os} ${cpu}"`,
      ),
    );
    assert.ok(recommended.includes(`Rust SDK for ${os} · ${cpu}`));
  }
});

test("Windows ARM64 cannot borrow the x64 signature, catalog or starter checksum", () => {
  const names = [...pair, "space3d-dotnet-starter-win-x64-signed.zip.sha256"];
  for (const part of ["runtime", "dotnet-starter", "dotnet", "dotnet-player", "dotnet-server"])
    names.push(`space3d-${part}-win-arm64.zip`, `space3d-${part}-win-arm64.zip.sha256`);
  names.push(
    "space3d-dotnet-starter-win-arm64-signed.zip",
    "space3d-runtime-win-arm64-signed.cat",
    "space3d-runtime-win-arm64-signed.cat.sha256",
  );
  assert.doesNotMatch(downloads({ tag, names }), /win-arm64/);
});
