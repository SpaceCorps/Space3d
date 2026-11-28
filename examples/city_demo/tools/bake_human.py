"""Bake the Quaternius "Animated Human" (CC0, COLLADA) into per-frame vertex data.

Usage: python -I bake_human.py <Animated Human.dae> <ClothedLightSkin.png> <out.bin> [first] [count] [step]

Parses the skin (bind shape, inverse bind matrices, weights) and the baked joint animation,
skins the mesh on the CPU for `count` frames starting at animation frame `first`, `step` apart,
and writes a compact file (little endian):

  u32 nv, u32 ni, u32 nframes
  nv * (u8 zone, u8 pad[3])                 zone: 0 skin, 1 pants, 2 shirt, 3 hair, 4 shoes
  ni * u32 indices
  nframes * nv * (i16 x, i16 y, i16 z)      positions, metres * 4096 (y up, feet at 0, facing +Z)
  nframes * nv * (i8 nx, i8 ny, i8 nz, i8)  normals * 127

The inputs are untrusted data: this script only parses them (no code from the files runs).
"""
import math
import os
import struct
import sys
import xml.etree.ElementTree as ET

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import pngdec

C = '{http://www.collada.org/2005/11/COLLADASchema}'


def mmul(a, b):
    return [sum(a[r * 4 + k] * b[k * 4 + c] for k in range(4)) for r in range(4) for c in range(4)]


def floats(el):
    return [float(x) for x in el.text.split()]


def rot_matrix(v):
    x, y, z = v[:3]
    a = math.radians(v[3])
    c, s = math.cos(a), math.sin(a)
    return [c + x * x * (1 - c), x * y * (1 - c) - z * s, x * z * (1 - c) + y * s, 0,
            y * x * (1 - c) + z * s, c + y * y * (1 - c), y * z * (1 - c) - x * s, 0,
            z * x * (1 - c) - y * s, z * y * (1 - c) + x * s, c + z * z * (1 - c), 0,
            0, 0, 0, 1]


def load(dae):
    r = ET.fromstring(open(dae, 'rb').read())
    geo = r.find(C + 'library_geometries')[0][0]
    srcs = {s.attrib['id']: floats(s.find(C + 'float_array')) for s in geo.findall(C + 'source')}
    g = {k: srcs[[i for i in srcs if i.endswith(k)][0]] for k in ('positions', 'normals', 'map-0')}
    pl = geo.find(C + 'polylist')
    vcount = [int(x) for x in pl.find(C + 'vcount').text.split()]
    p = [int(x) for x in pl.find(C + 'p').text.split()]
    skin = r.find(C + 'library_controllers')[0][0]
    bs = floats(skin.find(C + 'bind_shape_matrix'))
    ss = {s.attrib['id']: s for s in skin.findall(C + 'source')}
    sk = lambda k: ss[[i for i in ss if i.endswith(k)][0]]
    names = sk('joints').find(C + 'Name_array').text.split()
    ibs = floats(sk('bind_poses').find(C + 'float_array'))
    wts = floats(sk('weights').find(C + 'float_array'))
    vw = skin.find(C + 'vertex_weights')
    vc = [int(x) for x in vw.find(C + 'vcount').text.split()]
    vv = [int(x) for x in vw.find(C + 'v').text.split()]
    infl = []
    o = 0
    for n in vc:
        infl.append([(vv[o + 2 * i], wts[vv[o + 2 * i + 1]]) for i in range(n)])
        o += 2 * n
    invbind = {names[j]: ibs[j * 16:j * 16 + 16] for j in range(len(names))}
    vs = r.find(C + 'library_visual_scenes')[0]
    parent, rest = {}, {}

    def walk(n, par):
        for c in n.findall(C + 'node'):
            nm = c.attrib['id']
            if c.attrib.get('type') == 'JOINT':
                rest[nm] = floats(c.find(C + 'matrix'))
                parent[nm] = par
                walk(c, nm)
            else:
                walk(c, None)

    walk(vs, None)
    arm = [n for n in vs.iter(C + 'node') if n.attrib.get('id') == 'Human_Armature'][0]
    W = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]
    for el in arm:
        t = el.tag.replace(C, '')
        v = floats(el) if el.text else []
        if t == 'translate':
            m = [1, 0, 0, v[0], 0, 1, 0, v[1], 0, 0, 1, v[2], 0, 0, 0, 1]
        elif t == 'rotate':
            m = rot_matrix(v)
        elif t == 'scale':
            m = [v[0], 0, 0, 0, 0, v[1], 0, 0, 0, 0, v[2], 0, 0, 0, 0, 1]
        else:
            continue
        W = mmul(W, m)
    anims = {}
    for a in r.find(C + 'library_animations'):
        j = a.attrib['id'].split('Human_Armature_')[1].replace('_pose_matrix', '')
        outs = [s for s in a.iter(C + 'float_array') if s.attrib['id'].endswith('output-array')][0]
        anims[j] = floats(outs)
    return dict(g=g, vcount=vcount, p=p, bs=bs, names=names, infl=infl, invbind=invbind,
                parent=parent, rest=rest, arm_world=W, anims=anims)


def main(dae, tex, out, first=0, count=12, step=5):
    m = load(dae)
    g, parent, rest, anims = m['g'], m['parent'], m['rest'], m['anims']

    def world_mats(frame):
        wm = {}

        def get(j):
            if j in wm:
                return wm[j]
            local = anims[j][frame * 16:frame * 16 + 16] if frame is not None and j in anims else rest[j]
            par = parent[j]
            wm[j] = mmul(get(par) if par else m['arm_world'], local)
            return wm[j]

        for j in rest:
            get(j)
        return wm

    def sub(a, b): return [a[i] - b[i] for i in range(3)]
    def cross(a, b): return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    def norm(a):
        l = math.sqrt(sum(c * c for c in a)) or 1.0
        return [c / l for c in a]
    base = world_mats(0)
    at = lambda M: [M[3], M[7], M[11]]
    order = []
    def visit(j):
        if j in order: return
        if parent[j]: visit(parent[j])
        order.append(j)
    for j in rest: visit(j)
    up = norm(sub(at(base['Head']), at(base['Hips'])))
    toe = sub(at(base['LeftToe_End']), at(base['LeftFoot']))
    f0 = norm(cross(cross(up, toe), up))          # horizontal part of the toe direction
    axis = norm(cross(f0, up))                    # positive rotation about it swings a hanging limb forward

    def pose_mats(phi):
        sn, cs = math.sin(phi), math.cos(phi)
        sn2, cs2 = -sn, -cs
        flex = lambda c: max(0.0, c) ** 1.2
        hipL, hipR = 0.36 * sn, 0.36 * sn2
        kneeL, kneeR = -(0.04 + 0.62 * flex(cs)), -(0.04 + 0.62 * flex(cs2))
        ang = {
            'LeftUpLeg': hipL, 'RightUpLeg': hipR, 'LeftLeg': kneeL, 'RightLeg': kneeR,
            'LeftFoot': -0.55 * (hipL + kneeL), 'RightFoot': -0.55 * (hipR + kneeR),
            'LeftArm': -0.36 * sn, 'RightArm': 0.36 * sn,
            'LeftForeArm': 0.05 + 0.3 * max(0.0, -sn), 'RightForeArm': 0.05 + 0.3 * max(0.0, sn),
            'Spine': 0.01, 'Spine1': 0.01,
        }
        twist = {'Spine1': 0.10 * sn, 'Spine2': 0.08 * sn, 'Hips': -0.10 * sn}
        W = {}
        for j in order:
            local = anims[j][0:16] if j in anims else rest[j]
            pre = mmul(W[parent[j]] if parent[j] else m['arm_world'], local)
            for ax, a in ((axis, ang.get(j, 0.0)), (up, twist.get(j, 0.0))):
                if a:
                    p = at(pre)
                    R = rot_matrix(ax + [math.degrees(a)])
                    T1 = [1, 0, 0, p[0], 0, 1, 0, p[1], 0, 0, 1, p[2], 0, 0, 0, 1]
                    T0 = [1, 0, 0, -p[0], 0, 1, 0, -p[1], 0, 0, 1, -p[2], 0, 0, 0, 1]
                    pre = mmul(T1, mmul(R, mmul(T0, pre)))
            W[j] = pre
        return W

    w, h, bpp, rows = pngdec.decode(open(tex, 'rb').read())

    def zone_of_uv(ti):
        y = min(h - 1, max(0, int((1 - g['map-0'][ti * 2 + 1]) * h)))
        return 0 if y < 6 else 4 if y < 11 else 3 if y < 17 else 2 if y < 23 else 1

    key, verts, tris, off = {}, [], [], 0
    for n in m['vcount']:
        corner = []
        for k in range(n):
            vi_, ni_, ti_ = m['p'][(off + k) * 3:(off + k) * 3 + 3]
            kk = (vi_, ni_, zone_of_uv(ti_))
            if kk not in key:
                key[kk] = len(verts)
                verts.append((vi_, ni_, ti_))
            corner.append(key[kk])
        for k in range(1, n - 1):
            tris += [corner[0], corner[k], corner[k + 1]]
        off += n

    zones = [zone_of_uv(t) for (_, _, t) in verts]
    bs, names = m['bs'], m['names']

    def skin_frame(phi):
        wm = pose_mats(phi)
        mats = {j: mmul(wm[j], m['invbind'][j]) for j in names}
        P, N = [], []
        for (vi, ni, ti) in verts:
            v = [g['positions'][vi * 3 + i] for i in range(3)] + [1.0]
            v = [sum(bs[r * 4 + c] * v[c] for c in range(4)) for r in range(3)] + [1.0]
            nn = [g['normals'][ni * 3 + i] for i in range(3)]
            acc, accn, tw = [0.0] * 3, [0.0] * 3, 0.0
            for (j, wt) in m['infl'][vi]:
                mm = mats[names[j]]
                tw += wt
                for r_ in range(3):
                    acc[r_] += wt * sum(mm[r_ * 4 + c] * v[c] for c in range(4))
                    accn[r_] += wt * sum(mm[r_ * 4 + c] * nn[c] for c in range(3))
            if tw > 0:
                acc = [x / tw for x in acc]
            P.append(acc)
            N.append(accn)
        return P, N

    frames = [i * math.tau / count for i in range(count)]
    data = [skin_frame(f) for f in frames]
    # ground contact: the lowest vertex of every frame sits at y = 0 (the planted foot)
    yup = lambda q: [q[0], q[2], -q[1]]
    wm0 = base
    # y-up, facing +Z: f0 -> +Z, up -> +Y, via an orthonormal basis (side = up x f0 mirrored as needed)
    side = norm(cross(up, f0))
    conv = lambda q: [sum(q[i] * side[i] for i in range(3)) * -1.0, sum(q[i] * up[i] for i in range(3)), sum(q[i] * f0[i] for i in range(3))]
    # (x = -side . q keeps a right-handed frame: x = y cross z)
    Q0 = [conv(q) for q in data[0][0]]
    ymin = min(q[1] for q in Q0)
    ymax = max(q[1] for q in Q0)
    sc = 1.72 / (ymax - ymin)
    cx = sum(q[0] for q in Q0) / len(Q0)
    cz = sum(q[2] for q in Q0) / len(Q0)
    foot_z = []
    with open(out, 'wb') as f:
        # stride: the planted foot moves back by the swing range of the ankle every half cycle
        for phi in frames:
            W = pose_mats(phi)
            foot_z.append(conv(at(W['LeftFoot']))[2] * sc)
        cycle = 2 * (max(foot_z) - min(foot_z))
        f.write(struct.pack('<IIIf', len(verts), len(tris), len(frames), cycle))
        for z in zones:
            f.write(struct.pack('<B3x', z))
        for t in tris:
            f.write(struct.pack('<I', t))
        grounds = []
        for P, N in data:
            Q = [conv(q) for q in P]
            grounds.append(min(q[1] for q in Q))
            for q in Q:
                q = [(q[0] - cx) * sc, (q[1] - grounds[-1]) * sc, (q[2] - cz) * sc]
                f.write(struct.pack('<hhh', *[max(-32767, min(32767, round(c * 4096))) for c in q]))
        for P, N in data:
            for q in N:
                q = conv(q)
                l = math.sqrt(sum(c * c for c in q)) or 1
                f.write(struct.pack('<bbbx', *[round(c / l * 127) for c in q]))
    print('verts', len(verts), 'tris', len(tris) // 3, 'frames', count, 'scale', round(sc, 4), 'cycle metres', round(cycle, 3),
          'height', round((ymax - ymin) * sc, 2), file=sys.stderr)
    for k, (P, N) in enumerate(data):
        Q = [conv(q) for q in P]
        zs = [(q[2] - cz) * sc for q in Q]
        print(k, 'z', round(min(zs), 2), round(max(zs), 2), 'top', round((max(q[1] for q in Q) - grounds[k]) * sc, 3), file=sys.stderr)


if __name__ == '__main__':
    a = sys.argv
    main(a[1], a[2], a[3], int(a[4]) if len(a) > 4 else 0, int(a[5]) if len(a) > 5 else 12, int(a[6]) if len(a) > 6 else 5)
