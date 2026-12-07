"""Find the painted head and tail lights of the Kenney car models (CC0) and print their boxes.

Usage: python -I car_lights.py <assets/models dir>

The cars are coloured from one palette texture (`colormap`): the headlights are its pale yellow
swatches, the tail lights its dark red ones. For every model this reads the `body` node's
vertices, looks up the texel under each vertex's UV and takes the box of the light-coloured
vertices on each end, in model units with the body node's offset applied. The printed lines are
the `lights` table in `src/real.rs`: (x centre, half width, y low, y high, z) for the front and
the back light of the right side (the left one is mirrored).

The .glb files are only parsed (no code from them runs).
"""
import json
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pngdec

MODELS = ['sedan', 'sedan-sports', 'hatchback-sports', 'taxi', 'suv', 'suv-luxury', 'van', 'delivery',
          'truck', 'police']


def load(path):
    d = open(path, 'rb').read()
    n = struct.unpack_from('<I', d, 12)[0]
    return json.loads(d[20:20 + n]), d[20 + n + 8:]


def accessor(j, b, i):
    a = j['accessors'][i]
    v = j['bufferViews'][a['bufferView']]
    off = v.get('byteOffset', 0) + a.get('byteOffset', 0)
    nc = {'SCALAR': 1, 'VEC2': 2, 'VEC3': 3, 'VEC4': 4}[a['type']]
    fmt = {5126: 'f', 5123: 'H', 5125: 'I', 5121: 'B'}[a['componentType']]
    stride = v.get('byteStride', struct.calcsize(fmt) * nc)
    return [struct.unpack_from('<' + fmt * nc, b, off + k * stride) for k in range(a['count'])]


def head(c):
    r, g, b = c
    return r > 170 and g > 140 and r - b > 45


def tail(c):
    r, g, b = c
    return r - g > 45 and g < 95


def boxes(path):
    j, b = load(path)
    v = j['bufferViews'][j['images'][0]['bufferView']]
    w, h, bpp, rows = pngdec.decode(b[v.get('byteOffset', 0):v.get('byteOffset', 0) + v['byteLength']])
    node = next(n for n in j['nodes'] if n.get('name') == 'body')
    assert node.get('rotation') in (None, [0, 0, 0, 1]) and node.get('scale') is None
    t = node.get('translation', [0, 0, 0])
    pr = j['meshes'][node['mesh']]['primitives'][0]
    pos = accessor(j, b, pr['attributes']['POSITION'])
    uvs = accessor(j, b, pr['attributes']['TEXCOORD_0'])
    out = []
    for test, front in ((head, True), (tail, False)):
        pts = []
        for p, (u, vv) in zip(pos, uvs):
            x, y = min(w - 1, max(0, int(u * w))), min(h - 1, max(0, int(vv * h)))
            c = tuple(rows[y][x * bpp:x * bpp + 3])
            q = [p[i] + t[i] for i in range(3)]
            if test(c) and q[0] > 0.05 and (q[2] > 0) == front:
                pts.append(q)
        xs, ys, zs = [q[0] for q in pts], [q[1] for q in pts], [q[2] for q in pts]
        z = max(zs) if front else min(zs)
        # light vertices share their texel with the body around them: keep those on the end face
        face = [q for q in pts if abs(q[2] - z) < 0.12]
        xs, ys = [q[0] for q in face], [q[1] for q in face]
        x0, x1 = max(0.1, min(xs)), max(xs)
        if x1 - x0 < 0.12:
            x0 = x1 - 0.2
        out.append(((x0 + x1) / 2, (x1 - x0) / 2, min(ys), max(ys) if max(ys) > min(ys) + 0.05 else min(ys) + 0.1, z))
    return out


if __name__ == '__main__':
    for m in MODELS:
        f, r = boxes(os.path.join(sys.argv[1], 'kenney_%s.glb' % m))
        fmt = lambda l: '(%s)' % ', '.join('%.3f' % x for x in l)
        print('        ("%s", %s, %s),' % (m, fmt(f), fmt(r)))
