// Reads the PNG of `adb exec-out screencap -p`, for the emulator tests.
import { inflateSync } from "node:zlib";

/** The pixels of a picture of screencap: 8 bits a channel, not interlaced. */
export function pixels(png) {
  const width = png.readUInt32BE(16), height = png.readUInt32BE(20), size = png[25] === 6 ? 4 : 3;
  if (png[24] !== 8 || (png[25] !== 6 && png[25] !== 2) || png[28] !== 0) throw new Error("screencap gave another kind of PNG");
  const parts = [];
  for (let at = 8; at < png.length; at += 12 + png.readUInt32BE(at)) {
    if (png.toString("latin1", at + 4, at + 8) === "IDAT") parts.push(png.subarray(at + 8, at + 8 + png.readUInt32BE(at)));
  }
  const data = inflateSync(Buffer.concat(parts));
  const row = width * size, out = Buffer.alloc(row * height);
  for (let y = 0; y < height; y++) {
    const filter = data[y * (row + 1)];
    for (let x = 0; x < row; x++) {
      const at = y * row + x;
      const a = x >= size ? out[at - size] : 0, b = y > 0 ? out[at - row] : 0, c = x >= size && y > 0 ? out[at - row - size] : 0;
      const p = a + b - c, pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
      const add = [0, a, b, (a + b) >> 1, pa <= pb && pa <= pc ? a : pb <= pc ? b : c][filter];
      out[at] = (data[y * (row + 1) + 1 + x] + add) & 255;
    }
  }
  return { width, height, size, data: out };
}

/** The white pixels, as the game's texts and labels are, in a part of the picture given as shares of it. */
export function white({ width, height, size, data }, left, top, right, bottom) {
  let count = 0, across = 0, down = 0, first = width;
  for (let y = Math.round(height * top); y < height * bottom; y++) {
    for (let x = Math.round(width * left); x < width * right; x++) {
      const at = (y * width + x) * size;
      if (data[at] > 230 && data[at + 1] > 230 && data[at + 2] > 230) {
        (count++, (across += x), (down += y), (first = Math.min(first, x)));
      }
    }
  }
  return { count, x: across / count, y: down / count, first };
}
