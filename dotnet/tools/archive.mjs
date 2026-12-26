// Two small archive writers that give the same bytes for the same files on every computer: names in
// order, one fixed date, no owner, and no program outside Node.
import { crc32, constants, deflateRawSync, zstdCompressSync } from "node:zlib";

const DATE = 315532800; // 1 January 1980, the first day that a zip file can name
const sorted = (files) => Object.entries(files).sort(([a], [b]) => (a < b ? -1 : 1));

/** A .tar.zst of `{name: bytes}`. */
export function tarZst(files) {
  const parts = [];
  for (const [name, bytes] of sorted(files)) {
    if (Buffer.byteLength(name) > 99) throw new Error(`${name} is too long for a tar file`);
    const head = Buffer.alloc(512);
    const put = (at, text) => head.write(text, at, "utf8");
    const octal = (at, length, value) => put(at, value.toString(8).padStart(length - 1, "0"));
    put(0, name);
    octal(100, 8, 0o644);
    octal(108, 8, 0);
    octal(116, 8, 0);
    octal(124, 12, bytes.length);
    octal(136, 12, DATE);
    put(148, " ".repeat(8));
    put(156, "0");
    put(257, "ustar\x0000");
    octal(148, 7, head.reduce((sum, byte) => sum + byte, 0));
    head[154] = 0;
    parts.push(head, bytes, Buffer.alloc((512 - (bytes.length % 512)) % 512));
  }
  parts.push(Buffer.alloc(1024));
  return zstdCompressSync(Buffer.concat(parts), {
    params: { [constants.ZSTD_c_compressionLevel]: 19, [constants.ZSTD_c_checksumFlag]: 1 },
  });
}

/** A .zip of `{name: bytes}`; the names in `programs` can be run after unpacking on Linux and macOS. */
export function zip(files, programs = new Set()) {
  const parts = [], list = [];
  let at = 0;
  for (const [name, bytes] of sorted(files)) {
    const [path, packed] = [Buffer.from(name), deflateRawSync(bytes, { level: 9 })];
    // From "version needed" to "length of extra fields": the same in both headers.
    const same = Buffer.alloc(26);
    same.writeUInt16LE(20, 0);
    same.writeUInt16LE(0x0800, 2); // names are UTF-8
    same.writeUInt16LE(8, 4);
    same.writeUInt16LE(0x0021, 8);
    same.writeUInt32LE(crc32(bytes), 10);
    same.writeUInt32LE(packed.length, 14);
    same.writeUInt32LE(bytes.length, 18);
    same.writeUInt16LE(path.length, 22);
    const local = Buffer.concat([Buffer.from("PK\x03\x04", "latin1"), same, path, packed]);
    const rest = Buffer.alloc(14); // comment, disk, attributes
    rest.writeUInt32LE(((programs.has(name) ? 0o100755 : 0o100644) << 16) >>> 0, 6);
    rest.writeUInt32LE(at, 10);
    list.push(Buffer.concat([Buffer.from("PK\x01\x02\x14\x03", "latin1"), same, rest, path]));
    parts.push(local);
    at += local.length;
  }
  const directory = Buffer.concat(list);
  const end = Buffer.alloc(22);
  end.write("PK\x05\x06", 0, "latin1");
  end.writeUInt16LE(list.length, 8);
  end.writeUInt16LE(list.length, 10);
  end.writeUInt32LE(directory.length, 12);
  end.writeUInt32LE(at, 16);
  return Buffer.concat([...parts, directory, end]);
}
