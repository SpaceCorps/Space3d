"""Shrink the embedded textures of a GLB: every image is re-encoded as a JPEG at most `size`
pixels wide (ffmpeg), the rest of the file is kept byte for byte.

Usage: python -I shrink_glb.py <in.glb> <out.glb> <size> <ffmpeg quality 2..31> <scratch dir>

The input is untrusted data: it is only parsed, nothing in it is executed.
"""
import json
import os
import struct
import subprocess
import sys


def main(src, dst, size, q, scratch):
    d = open(src, 'rb').read()
    jl, jt = struct.unpack('<II', d[12:20])
    j = json.loads(d[20:20 + jl])
    bl, bt = struct.unpack('<II', d[20 + jl:28 + jl])
    binchunk = d[28 + jl:28 + jl + bl]
    views = j['bufferViews']
    new = {}
    os.makedirs(scratch, exist_ok=True)
    for i, im in enumerate(j['images']):
        bv = views[im['bufferView']]
        raw = binchunk[bv.get('byteOffset', 0):bv.get('byteOffset', 0) + bv['byteLength']]
        ext = 'png' if im.get('mimeType') == 'image/png' else 'jpg'
        a, b = os.path.join(scratch, f'in{i}.{ext}'), os.path.join(scratch, f'out{i}.jpg')
        open(a, 'wb').write(raw)
        subprocess.run(['ffmpeg', '-loglevel', 'error', '-y', '-i', a, '-vf',
                        f"scale='min({size},iw)':-2:flags=lanczos", '-q:v', str(q), b], check=True)
        new[im['bufferView']] = open(b, 'rb').read()
        im['mimeType'] = 'image/jpeg'
    out = bytearray()
    for k, bv in enumerate(views):
        while len(out) % 4:
            out.append(0)
        data = new.get(k, binchunk[bv.get('byteOffset', 0):bv.get('byteOffset', 0) + bv['byteLength']])
        bv['byteOffset'] = len(out)
        bv['byteLength'] = len(data)
        out += data
    while len(out) % 4:
        out.append(0)
    j['buffers'][0]['byteLength'] = len(out)
    js = json.dumps(j, separators=(',', ':')).encode()
    js += b' ' * (-len(js) % 4)
    total = 12 + 8 + len(js) + 8 + len(out)
    with open(dst, 'wb') as f:
        f.write(struct.pack('<III', 0x46546C67, 2, total))
        f.write(struct.pack('<II', len(js), jt) + js)
        f.write(struct.pack('<II', len(out), bt) + bytes(out))


if __name__ == '__main__':
    main(sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4]), sys.argv[5])
