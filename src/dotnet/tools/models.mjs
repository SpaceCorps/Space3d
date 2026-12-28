// node tools/models.mjs: are models and pictures from files really on the screen? The same scene is drawn with and
// without them, and the two pictures have to differ where they stand (docs/pictures/7-models.png).
import { cpSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import path from "node:path";
import { artifacts, root } from "./parts.mjs";
import { open, sleep } from "./chrome.mjs";
import { serve } from "./serve.mjs";
import { ready } from "./measure/common.mjs";

const without = path.join(artifacts, "without/models");
rmSync(without, { recursive: true, force: true });
cpSync("samples/models", without, { recursive: true });
const scene = path.join(without, "assets/scene.ron");
writeFileSync(scene, readFileSync(scene, "utf8").split("\n").filter((line) => !/"File"|"TextureSource"|"Body": \{"kind": "dynamic"\}/.test(line)).join("\n"));

const pictures = [];
for (const [game, name] of [["samples/models", "7-models.png"], [without, "without.png"]]) {
  const server = await serve(game);
  const chrome = await open(server.url, path.join(artifacts, "chrome-models"));
  await ready(chrome);
  await sleep(4000); // the falling one lands
  pictures.push(readFileSync(await chrome.shot(name)).toString("base64"));
  const error = await chrome.evaluate(`document.getElementById("error").textContent`);
  if (error) { console.log(`${game}: ${error}`); process.exitCode = 1; }
  if (pictures.length === 2) {
    // Left the parked ship, right the one that fell, in the middle the crate with its picture.
    const [left, middle, right] = await chrome.evaluate(`(async () => {
      const [a, b] = await Promise.all(${JSON.stringify(pictures)}.map(async (one) => {
        const image = await createImageBitmap(await (await fetch("data:image/png;base64," + one)).blob());
        const canvas = new OffscreenCanvas(image.width, image.height).getContext("2d");
        canvas.drawImage(image, 0, 0);
        return canvas.getImageData(0, 0, image.width, image.height);
      }));
      const parts = [0, 0, 0];
      for (let i = 0; i < a.data.length; i += 4)
        if (Math.abs(a.data[i] - b.data[i]) + Math.abs(a.data[i + 1] - b.data[i + 1]) + Math.abs(a.data[i + 2] - b.data[i + 2]) > 40)
          parts[Math.floor((i / 4 % a.width) * 3 / a.width)]++;
      return parts;
    })()`);
    console.log(`pixels that only the models and the picture draw: ship at rest ${left}, crate ${middle}, ship that fell ${right}`);
    if (Math.min(left, middle, right) < 1000) { console.log("something is not shown"); process.exitCode = 1; }
  }
  await chrome.close();
  server.close();
}
cpSync(path.join(artifacts, "chrome-models/7-models.png"), path.join(root, "docs/pictures/7-models.png"));
rmSync(path.dirname(without), { recursive: true, force: true });
