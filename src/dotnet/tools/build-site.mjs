// node tools/build-site.mjs: artifacts/site from artifacts/engine and the published .NET part.
import { readFileSync, statSync } from "node:fs";
import path from "node:path";
import { filesIn, makeSite, site } from "./parts.mjs";

makeSite();
const parts = { engine: 0, ".NET": 0, "Space3d library": 0, loader: 0 }, raw = { ...parts };
for (const file of filesIn(site).filter((file) => !file.endsWith(".br"))) {
  const part = file.startsWith("engine") ? "engine" : file.includes("Space3d") ? "Space3d library" : file.startsWith("_framework") ? ".NET" : "loader";
  parts[part] += statSync(path.join(site, `${file}.br`)).size;
  raw[part] += readFileSync(path.join(site, file)).length;
}
for (const part in parts) console.log(`${part.padEnd(16)} ${String(raw[part]).padStart(10)} bytes, brotli ${String(parts[part]).padStart(9)}`);
