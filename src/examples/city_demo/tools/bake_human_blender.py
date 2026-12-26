"""Bake the "Walk" action of the Quaternius "Animated Human" (CC0) into per-frame vertex data.

Runs inside Blender (tested with 5.2), on the .blend from the CC0 zip
(https://opengameart.org/content/animated-human-low-poly):

  blender -b --disable-autoexec --factory-startup "Animated Human.blend" \
      --python bake_human_blender.py -- <out.bin> [frames] [hold]

With `hold` the right arm is held still, forearm raised in front of the chest (holding an
umbrella); the bake then also prints where that fist is (`HAND x y z`, metres, our axes) for
the umbrella shaft in `people.rs`.

Blender skins the mesh (its own armature modifier) at `frames` evenly spaced times of one loop
of the Walk action, plus one standing frame after them (Idle pose, legs as in the rest pose),
and writes (little endian):

  u32 nv, u32 ni, u32 nframes, f32 cycle   nframes walk frames; cycle: ground distance (m) of one loop
  nv * (u8 zone, u8 pad[3])                zone: 0 skin, 1 pants, 2 shirt, 3 hair, 4 shoes
  ni * u32 indices
  (nframes + 1) * nv * (i16 x, i16 y, i16 z)  positions, metres * 4096 (y up, feet at 0, facing +Z)
  (nframes + 1) * nv * (i8 nx, i8 ny, i8 nz, i8) normals * 127   (the last frame: standing)

`--disable-autoexec` keeps any script stored in the downloaded .blend from running.
"""
import math
import struct
import sys

import bpy
from mathutils import Vector

HEIGHT = 1.72
TEX_H = 32  # the zone rows below are texel rows of the 32 x 32 Clothed*.png


def zone_of_v(v):
    y = min(TEX_H - 1, max(0, int((1 - v) * TEX_H)))
    return 0 if y < 6 else 4 if y < 11 else 3 if y < 17 else 2 if y < 23 else 1


def main(out, count, hold):
    sc = bpy.context.scene
    arm = bpy.data.objects['Human Armature']
    body = bpy.data.objects['Human_Mesh']
    def use(name):
        act = bpy.data.actions[name]
        arm.animation_data.action = act
        if hasattr(arm.animation_data, 'action_slot') and act.slots:
            arm.animation_data.action_slot = act.slots[0]
        return act

    act = use('Walk')
    start, end = act.frame_range  # the last frame repeats the first: one loop is [start, end)
    times = [start + (end - start) * i / count for i in range(count)]

    def hold_arm():
        # the walk's own frame (Blender world: z up, it faces -y, its right is -x), in armature space
        to_arm = arm.matrix_world.to_3x3().inverted()
        up, fwd, side = (to_arm @ Vector(v) for v in ((0, 0, 1), (0, -1, 0), (-1, 0, 0)))
        fore = fwd * 0.8 + up * 0.55 - side * 0.25
        for name, d in (('RightArm', -up * 0.92 + fwd * 0.3 + side * 0.12),
                        ('RightForeArm', fore), ('RightHand', fore)):
            bpy.context.view_layer.update()
            pb = arm.pose.bones[name]
            m = pb.matrix.copy()
            rot = m.to_3x3().col[1].normalized().rotation_difference(d.normalized()).to_matrix() @ m.to_3x3()
            n = rot.to_4x4()
            n.translation = m.translation
            pb.matrix = n
        bpy.context.view_layer.update()

    def frame(t):
        sc.frame_set(int(math.floor(t)), subframe=t - math.floor(t))
        if hold:
            # the walk everywhere but the held arm: freeze this frame's pose, then bend the arm
            act = arm.animation_data.action
            basis = {b.name: b.matrix_basis.copy() for b in arm.pose.bones}
            arm.animation_data.action = None
            for b in arm.pose.bones:
                b.matrix_basis = basis[b.name]
            hold_arm()
        ev = body.evaluated_get(bpy.context.evaluated_depsgraph_get())
        me = ev.to_mesh()
        me.calc_loop_triangles()
        w = body.matrix_world
        rot = w.to_3x3()
        pos = [w @ v.co for v in me.vertices]
        nrm = [(rot @ n.vector).normalized() for n in me.corner_normals]
        uv = me.uv_layers.active.data
        tris = [(t.loops[:], t.vertices[:]) for t in me.loop_triangles]
        loop_uv = [uv[i].uv[1] for i in range(len(me.loops))]
        ev.to_mesh_clear()
        if hold and act is not None:
            use(act.name)
        return pos, nrm, tris, loop_uv, None

    pos0, nrm0, tris, loop_uv, _ = frame(times[0])
    # the model is barefoot (its feet map to the skin row): skin that follows a foot or toe bone
    # most is a shoe
    groups = {g.index: g.name for g in body.vertex_groups}
    shod = set()
    for v in body.data.vertices:
        if v.groups:
            g = max(v.groups, key=lambda g: g.weight)
            if any(k in groups.get(g.group, '') for k in ('Foot', 'Toe')):
                shod.add(v.index)

    def zone(v, l):
        z = zone_of_v(loop_uv[l])
        return 4 if z == 0 and v in shod else z

    # one output vertex per (mesh vertex, colour zone, corner normal): flat facets stay flat
    key, verts, idx = {}, [], []
    for loops, vs in tris:
        for l, v in zip(loops, vs):
            n = nrm0[l]
            k = (v, zone(v, l), round(n.x, 2), round(n.y, 2), round(n.z, 2))
            if k not in key:
                key[k] = len(verts)
                verts.append((v, l, k[1]))
            idx.append(key[k])
        # Blender winds counter-clockwise like the engine; the axis change below keeps handedness

    # Blender world: z up, the walk faces -y.  Ours: y up, facing +z, x = y cross z.
    conv = lambda p: (p.x, p.z, -p.y)  # a rotation (det +1), so the winding is kept
    frames = [frame(t) for t in times]
    # standing: the Idle pose (its first frame) above the hips, the legs straight as in the rest
    # pose (the Idle stands in a wide stagger that reads as a frozen stride)
    use('Idle')
    sc.frame_set(int(bpy.data.actions['Idle'].frame_range[0]))
    basis = {b.name: b.matrix_basis.copy() for b in arm.pose.bones}
    arm.animation_data.action = None
    leg = ('UpLeg', 'Leg', 'Foot', 'Toe')
    for b in arm.pose.bones:
        if any(k in b.name for k in leg):
            b.matrix_basis.identity()
        else:
            b.matrix_basis = basis[b.name]
    stand = frame(sc.frame_current)
    use('Walk')
    lo = min(conv(frames[0][0][v])[1] for v, _, _ in verts)
    hi = max(conv(frames[0][0][v])[1] for v, _, _ in verts)
    s = HEIGHT / (hi - lo)
    q0 = [conv(frames[0][0][v]) for v, _, _ in verts]
    cx = sum(q[0] for q in q0) / len(q0)
    cz = sum(q[2] for q in q0) / len(q0)

    # stride: while a foot is planted it slides back at walking speed; measure that slide on the
    # lowest vertex of each frame (the planted sole) between neighbouring frames.  Around the
    # hand-over the lowest vertex is the toe of the foot that lifts, so take the median frame.
    slides = []
    for i in range(count):
        a, b = frames[i][0], frames[(i + 1) % count][0]
        v = min(range(len(a)), key=lambda j: a[j].z)
        slides.append((conv(a[v])[2] - conv(b[v])[2]) * s)
    cycle = sorted(slides)[count // 2] * count

    if hold:
        # the fist: the front-most skin of the raised forearm (in front of the chest, right side)
        hands = []
        for pos, _, _, _, _ in frames:
            q = [conv(pos[v]) for v, _, _ in verts]
            ground = min(p[1] for p in q)
            q = [((p[0] - cx) * s, (p[1] - ground) * s, (p[2] - cz) * s) for p in q]
            arm_skin = [p for p, (_, _, z) in zip(q, verts) if z == 0 and p[2] > 0.12 and 0.9 < p[1] < 1.5 and p[0] < 0.05]
            front = max(p[2] for p in arm_skin)
            fist = [p for p in arm_skin if p[2] > front - 0.09]
            hands.append([sum(p[i] for p in fist) / len(fist) for i in range(3)])
        avg = [sum(h[i] for h in hands) / len(hands) for i in range(3)]
        spread = max(max(abs(h[i] - avg[i]) for h in hands) for i in range(3))
        print('HAND %.3f %.3f %.3f spread %.3f' % (avg[0], avg[1], avg[2], spread))

    with open(out, 'wb') as f:
        f.write(struct.pack('<IIIf', len(verts), len(idx), count, cycle))
        for _, _, z in verts:
            f.write(struct.pack('<B3x', z))
        for i in idx:
            f.write(struct.pack('<I', i))
        for pos, _, _, _, _ in frames + [stand]:
            q = [conv(pos[v]) for v, _, _ in verts]
            ground = min(p[1] for p in q)
            for p in q:
                c = ((p[0] - cx) * s, (p[1] - ground) * s, (p[2] - cz) * s)
                f.write(struct.pack('<hhh', *[max(-32767, min(32767, round(x * 4096))) for x in c]))
        for _, nrm, _, _, _ in frames + [stand]:
            for _, l, _ in verts:
                n = conv(nrm[l])
                f.write(struct.pack('<bbbx', *[max(-127, min(127, round(x * 127))) for x in n]))
    print('BAKE verts', len(verts), 'tris', len(idx) // 3, 'frames', count, 'scale', round(s, 4),
          'cycle m', round(cycle, 3), 'loop s', round((end - start) / sc.render.fps, 3))


if __name__ == '__main__':
    a = sys.argv[sys.argv.index('--') + 1:]
    main(a[0], int(a[1]) if len(a) > 1 else 24, len(a) > 2 and a[2] == 'hold')
