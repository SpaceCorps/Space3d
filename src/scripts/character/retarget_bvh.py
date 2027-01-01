#!/usr/bin/env python3
"""Space3D generic BVH→Blender armature→GLB authoring tool (Blender background Python).
Inputs are user-authorized assets; no motion recordings or meshes bundled. Profile explicitly
selects a reference pose, axis basis, motion interval, root policy and mapped target bones.
"""
import argparse
import json
import math
import os
import struct
import tempfile
from pathlib import Path
import re
import sys

import bpy
from mathutils import Matrix, Quaternion, Vector


def require(condition, message):
    if not condition:
        raise ValueError(message)


def parse_bvh(path):
    require(path.stat().st_size <= 64 * 1024 * 1024, "BVH exceeds 64 MiB authoring limit")
    text = path.read_text(encoding="utf-8-sig")
    hierarchy, separator, motion = text.partition("MOTION")
    require(bool(separator), "BVH missing MOTION")
    tokens = iter(re.findall(r"[^\s{}]+|[{}]", hierarchy))
    bones = {}
    columns = 0

    def expect(word):
        require(next(tokens) == word, f"BVH expected {word}")

    def joint(kind, parent, depth):
        nonlocal columns
        require(depth < 128 and len(bones) < 1024, "BVH hierarchy limit")
        if kind == "End":
            expect("Site")
            name = parent + ".end"
        else:
            require(kind in ("ROOT", "JOINT"), "unsupported BVH hierarchy token")
            name = next(tokens)
        require(name not in bones, f"duplicate BVH joint {name}")
        expect("{")
        expect("OFFSET")
        offset = Vector([float(next(tokens)) for _ in range(3)])
        require(all(math.isfinite(v) for v in offset), "non-finite offset")
        token = next(tokens)
        channels = []
        if token == "CHANNELS":
            count = int(next(tokens))
            require(0 <= count <= 6, "invalid BVH channels")
            channels = [next(tokens) for _ in range(count)]
            require(len(set(channels)) == len(channels) and all(c in [a + p for a in "XYZ" for p in ("position", "rotation")] for c in channels), "invalid BVH channel")
            token = next(tokens)
        start = columns
        columns += len(channels)
        bones[name] = (parent, offset, channels, start)
        while token != "}":
            joint(token, name, depth + 1)
            token = next(tokens)

    expect("HIERARCHY")
    expect("ROOT")
    joint("ROOT", None, 0)
    require(next(tokens, None) is None, "trailing hierarchy data")
    lines = [line.strip() for line in motion.splitlines() if line.strip()]
    require(len(lines) >= 3 and lines[0].startswith("Frames:") and lines[1].startswith("Frame Time:"), "invalid BVH motion header")
    count = int(lines[0].split(":", 1)[1])
    dt = float(lines[1].split(":", 1)[1])
    require(2 <= count <= 200_000 and 0 < columns <= 6144 and count * columns <= 12_000_000 and math.isfinite(dt) and dt > 0, "BVH motion budget exceeded")
    require(count == len(lines) - 2, "BVH frame count mismatch")
    data = []
    for line in lines[2:]:
        row = tuple(map(float, line.split()))
        require(len(row) == columns and all(math.isfinite(x) for x in row), "invalid BVH motion row")
        data.append(row)
    return bones, data, dt


def evaluate(bones, row, basis):
    positions, rotations = {}, {}
    for name, (parent, offset, channels, start) in bones.items():
        local = Matrix.Translation(offset)
        for channel, value in zip(channels, row[start:start + len(channels)]):
            axis = channel[0]
            if channel.endswith("position"):
                delta = Vector((0, 0, 0)); delta["XYZ".index(axis)] = value
                local = local @ Matrix.Translation(delta)
            else:
                local = local @ Matrix.Rotation(math.radians(value), 4, axis)
        parent_world = Matrix.Identity(4) if parent is None else rotations[parent].to_matrix().to_4x4()
        if parent is not None: parent_world.translation = positions[parent]
        world = parent_world @ local
        positions[name] = world.to_translation()
        rotations[name] = world.to_quaternion()
    return ({k: basis @ v for k, v in positions.items()}, {k: (basis.to_quaternion() @ v).normalized() for k, v in rotations.items()})


def sample_pose(bones, data, dt, seconds, basis):
    t = min(max(seconds / dt, 0.0), len(data) - 1)
    a = int(t); b = min(a + 1, len(data) - 1); alpha = t - a
    p, q = evaluate(bones, data[a], basis)
    if alpha == 0:
        return p, q
    r, s = evaluate(bones, data[b], basis)
    return ({k: p[k].lerp(r[k], alpha) for k in p}, {k: q[k].slerp(s[k], alpha) for k in q})


def profile_checked(profile, rig, bones, frame_count, dt):
    require(profile.get("schema_version") == 1, "profile version must be 1")
    fps = profile["fps"]
    require(isinstance(fps, int) and 1 <= fps <= 120, "fps out of range")
    start, end, rest = (int(profile[k]) for k in ("start_frame", "end_frame", "reference_frame"))
    require(0 <= start < end < frame_count and 0 <= rest < frame_count, "invalid frame range/reference")
    steps = round((end - start) * dt * fps)
    require(1 <= steps <= 7200 and abs(steps / fps - (end - start) * dt) < dt * 0.51, "clip interval not representable at bake FPS")
    basis = Matrix(profile["source_to_target_basis"])
    require(len(basis) == 3 and len(basis[0]) == 3 and abs(basis.determinant() - 1) < 1e-5 and max(abs(v) for row in (basis @ basis.transposed() - Matrix.Identity(3)) for v in row) < 1e-5, "basis must be a proper orthonormal rotation")
    require(steps * len(rig.pose.bones) <= 1_000_000, "target bake work budget exceeded")
    mapping = profile["mapping"]
    require(isinstance(mapping, dict) and 1 <= len(mapping) <= 1024, "invalid bone mapping")
    for target, rule in mapping.items():
        require(target in rig.pose.bones and rule["source"] in bones, f"unmapped source/target {target}")
        require(rule["mode"] in ("orientation", "aim"), "unknown mapping mode")
        if rule["mode"] == "aim":
            require(rule["child"] in bones and bones[rule["child"]][0] == rule["source"], "aim requires direct source child")
    root = profile["root"]
    require(root["target"] in mapping and root["source"] in bones and rig.pose.bones[root["target"]].parent is None, "root mapping requires root target bone")
    require(root["policy"] in ("in_place", "preserve", "stationary"), "unsupported root policy")
    scale = float(root["scale"])
    require(math.isfinite(scale) and 0 < scale <= 100, "invalid root scale")
    loop = float(profile.get("loop_correction_fraction", 0))
    require(0 <= loop <= 0.5, "loop correction fraction out of range")
    require(not loop or root["policy"] != "preserve", "loop correction must not remove preserved root travel")
    # Optional floor compensation is bone-contact reference only, not a foot-lock IK solver.
    contact = profile.get("contacts", [])
    require(all(c["target"] in rig.pose.bones and c["source"] in bones for c in contact), "invalid contact pair")
    return fps, start, end, rest, steps, basis, mapping, root, scale, loop, contact


def label_single_clip(exported, output, clip_name, fps, steps, root_name, expected_root):
    """Publish exactly the new baked action. Blender versions can otherwise merge stale
    datablocks into ACTIVE_ACTIONS even after an object's previous action was unlinked.
    Validate actual binary sampler times/values and root motion before naming the clip.
    """
    raw = exported.read_bytes()
    require(len(raw) >= 20 and raw[:4] == b"glTF" and struct.unpack_from("<II", raw, 4) == (2, len(raw)), "invalid exported GLB header")
    size, kind = struct.unpack_from("<I4s", raw, 12)
    require(kind == b"JSON" and 20 + size + 8 <= len(raw), "invalid exported GLB JSON chunk")
    doc = json.loads(raw[20:20 + size])
    bin_size, bin_kind = struct.unpack_from("<I4s", raw, 20 + size)
    require(bin_kind == b"BIN\0" and 28 + size + bin_size == len(raw), "invalid exported GLB binary chunk")
    binary = memoryview(raw)[28 + size:]
    clips = doc.get("animations", [])
    require(len(clips) == 1, "expected exactly one exported active clip")
    clip = clips[0]
    channels = [(c["target"]["node"], c["target"]["path"]) for c in clip["channels"]]
    require(channels and len(channels) == len(set(channels)), "export produced empty or duplicate animation channels")
    require(len(expected_root) == steps + 1 and steps > 0 and fps > 0, "invalid expected bake range")
    duration = steps / fps
    tolerance = 0.00005

    def floats(index, shape, width):
        a = doc["accessors"][index]
        require(a["componentType"] == 5126 and a["type"] == shape and not a.get("sparse") and not a.get("normalized"), "unsupported exported animation accessor")
        count = a["count"]
        require(isinstance(count, int) and 2 <= count <= steps + 1, "exported animation has an invalid key count")
        v = doc["bufferViews"][a["bufferView"]]
        require(v["buffer"] == 0, "external animation buffer in exported GLB")
        offset, length = v.get("byteOffset", 0), v["byteLength"]
        local, stride = a.get("byteOffset",0), v.get("byteStride",width*4)
        require(offset >= 0 and local >= 0 and stride >= width*4 and offset + length <= len(binary) and local + (count-1)*stride + width*4 <= length, "exported animation accessor outside its buffer view")
        values = [struct.unpack_from("<" + "f"*width, binary, offset+local+i*stride) for i in range(count)]
        require(all(math.isfinite(x) for value in values for x in value), "non-finite exported animation values")
        return values

    root_nodes = [i for i,n in enumerate(doc.get("nodes",[])) if n.get("name") == root_name]
    require(len(root_nodes) == 1, "exported root joint name is absent or ambiguous")
    root_track = None
    for channel in clip["channels"]:
        sampler = clip["samplers"][channel["sampler"]]
        path = channel["target"]["path"]
        require(path in ("translation","rotation","scale"), "unsupported exported animation channel")
        mode = sampler.get("interpolation","LINEAR")
        require(mode in ("LINEAR","STEP"), "unsupported exported animation interpolation")
        times = [value[0] for value in floats(sampler["input"], "SCALAR", 1)]
        values = floats(sampler["output"], "VEC4" if path == "rotation" else "VEC3", 4 if path == "rotation" else 3)
        require(len(times) == len(values), "exported animation input/output count mismatch")
        label = f"{doc['nodes'][channel['target']['node']].get('name')} {path}"
        require(abs(times[0]) <= tolerance and abs(times[-1]-duration) <= tolerance, f"stale or truncated exported {label}: {times[0]}..{times[-1]}, expected 0..{duration}")
        require(all(b > a for a,b in zip(times,times[1:])) and all(abs(t-round(t*fps)/fps)<=tolerance for t in times), f"invalid exported frame times in {label}")
        if channel["target"]["node"] == root_nodes[0] and path == "translation":
            root_track = times,values,mode
    require(root_track is not None, "no explicit root translation in exported clip")
    times, values, mode = root_track
    first = Vector(values[0]); j = 0
    origin = expected_root[0]
    for i, expected in enumerate(expected_root):
        t = i/fps
        while j+1 < len(times) and times[j+1] <= t+tolerance:
            j += 1
        value = Vector(values[j])
        if mode == "LINEAR" and j+1 < len(times):
            alpha = max(0.,min(1.,(t-times[j])/(times[j+1]-times[j])))
            value = value.lerp(Vector(values[j+1]), alpha)
        delta = expected-origin
        # Blender armature Z-up to glTF Y-up, identity export armature, root bone has no parent.
        expected_delta = Vector((delta.x,delta.z,-delta.y))
        require((value-first-expected_delta).length <= 0.0002 + expected_delta.length*0.0001, f"exported root translation disagrees with newly baked motion at frame {i}")

    clip["name"] = clip_name
    payload = json.dumps(doc, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    payload += b" " * (-len(payload) % 4)
    tail = raw[20 + size:]
    result = struct.pack("<4sIII4s", b"glTF", 2, 20 + len(payload) + len(tail), len(payload), b"JSON") + payload + tail
    # The temporary file is complete before publishing. Hard-link fails on an existing path,
    # rather than silently replacing any file made after the initial check.
    normalized = exported.with_name("named.glb")
    normalized.write_bytes(result)
    os.link(normalized, output)


def bake(args):
    require(bpy.app.background, "run retargeting in an isolated Blender background process; do not modify an interactive scene")
    require(args.output.suffix.lower() == ".glb" and not args.output.exists(), "refusing to overwrite an existing output or non-GLB destination")
    profile = json.loads(args.profile.read_text(encoding="utf-8"))
    bones, data, dt = parse_bvh(args.bvh)
    rig = bpy.data.objects.get(args.rig)
    require(rig is not None and rig.type == "ARMATURE", "target armature does not exist")
    require(rig.matrix_world.is_identity and rig.parent is None and not rig.constraints, "apply target armature transforms and use an unparented unconstrained export rig")
    require(not any(p.constraints for p in rig.pose.bones), "bake target must be an unconstrained export rig")
    require(not rig.animation_data or not (rig.animation_data.nla_tracks or rig.animation_data.drivers), "target export rig has NLA tracks or drivers")
    require(not rig.data.animation_data, "target armature data must not have animation or drivers")
    meshes = [obj for obj in bpy.context.scene.objects if obj.type == "MESH" and any(m.type == "ARMATURE" and m.object == rig for m in obj.modifiers)]
    require(bool(meshes) and all(obj.data.shape_keys is None for obj in meshes), "export requires skinned meshes without unsupported shape keys")
    require(all(not obj.animation_data and not obj.data.animation_data and not obj.constraints and obj.parent in (None, rig) for obj in meshes), "export meshes must not have their own animation, drivers, constraints or external parent")
    fps, start, end, rest, steps, basis, mapping, root, scale, loop, contacts = profile_checked(profile, rig, bones, len(data), dt)
    initial_p, initial_q = evaluate(bones, data[rest], basis)
    start_p, _ = evaluate(bones, data[start], basis)
    end_p, _ = evaluate(bones, data[end], basis)
    travel = end_p[root["source"]] - start_p[root["source"]]
    # Blender authoring profile uses Z up. Exact evaluated source travel is reported, not invented.
    horizontal_travel = Vector((travel.x, travel.y, 0))
    rig.animation_data_clear()
    # ACTIVE_ACTIONS in Blender 4.3 can gather old fake-user actions even after this
    # rig unlinks them. Remove every pre-existing action in the isolated background
    # session only (source .blend is never saved). No other prior animation can export.
    retired_actions = len(bpy.data.actions)
    for previous_action in list(bpy.data.actions):
        bpy.data.actions.remove(previous_action, do_unlink=True)
    require(len(bpy.data.actions) == 0, "could not isolate old animation datablocks")
    rig.animation_data_create()
    for p in rig.pose.bones:
        p.rotation_mode = "QUATERNION"
        p.location = (0, 0, 0); p.rotation_quaternion = Quaternion(); p.scale = (1, 1, 1)
    parent_order = sorted(rig.pose.bones, key=lambda p: len(p.parent_recursive))
    source_floor = 0.
    if contacts:
        require(end - start <= 20_000, "contact analysis source frame budget")
        source_floor = min(min(positions[c["source"]].z for c in contacts) for positions, _ in (evaluate(bones, data[f], basis) for f in range(start, end + 1)))
    floor = float(profile.get("target_contact_height", 0.0))
    require(math.isfinite(floor), "invalid target contact height")
    poses = []
    for i in range(steps + 1):
        pos, rot = sample_pose(bones, data, dt, start * dt + i / fps, basis)
        for p in parent_order:
            p.location = (0, 0, 0); p.rotation_quaternion = Quaternion(); p.scale = (1, 1, 1)
        root_bone = rig.pose.bones[root["target"]]
        displacement = pos[root["source"]] - start_p[root["source"]]
        if root["policy"] == "in_place": displacement -= horizontal_travel * (i / steps)
        if root["policy"] == "stationary": displacement.x = displacement.y = 0
        root_bone.location = root_bone.bone.matrix_local.to_3x3().inverted() @ (scale * displacement)
        bpy.context.view_layer.update()
        for p in parent_order:
            rule = mapping.get(p.name)
            if rule is None:
                continue
            source = rule["source"]
            if rule["mode"] == "orientation":
                delta = rot[source] @ initial_q[source].inverted()
            else:
                direction = pos[rule["child"]] - pos[source]
                require(direction.length > 1e-8, "degenerate source aim direction")
                rest_direction = p.bone.tail_local - p.bone.head_local
                delta = rest_direction.normalized().rotation_difference(direction.normalized())
            bind = p.bone.matrix_local.to_quaternion()
            parent = p.parent.matrix.to_quaternion() if p.parent else Quaternion()
            parent_bind = p.parent.bone.matrix_local.to_quaternion() if p.parent else Quaternion()
            p.rotation_quaternion = ((parent @ parent_bind.inverted() @ bind).inverted() @ delta @ bind).normalized()
            bpy.context.view_layer.update()
        if contacts:
            desired = floor + max(0., min(pos[c["source"]].z for c in contacts) - source_floor) * scale
            actual = min(rig.pose.bones[c["target"]].head.z for c in contacts)
            root_bone.location += root_bone.bone.matrix_local.to_3x3().inverted() @ Vector((0, 0, desired - actual))
            bpy.context.view_layer.update()
        poses.append({p.name: (p.location.copy(), p.rotation_quaternion.copy()) for p in parent_order})
    scene = bpy.context.scene
    scene.render.fps = fps; scene.render.fps_base = 1.; scene.frame_start = 1; scene.frame_end = steps + 1
    scene.use_preview_range = False
    first, last = poses[0], poses[-1]
    max_location_error = max((first[n][0] - last[n][0]).length for n in first)
    max_rotation_error = max(2 * math.acos(min(1., abs(first[n][1].dot(last[n][1])))) for n in first)
    previous_quats = {}
    expected_root = []
    root_bind = rig.pose.bones[root["target"]].bone.matrix_local.to_3x3()
    for i, pose in enumerate(poses):
        scene.frame_set(i + 1)
        blend = max(0., (i / steps - (1 - loop)) / loop) if loop else 0.
        blend *= blend * (3 - 2 * blend)
        for p in parent_order:
            l, q = pose[p.name]; fl, fq = first[p.name]; ll, lq = last[p.name]
            correction = lq.inverted() @ fq
            if correction.w < 0: correction.negate()
            p.location = l + (fl - ll) * blend
            if p.name == root["target"]: expected_root.append(root_bind @ p.location)
            baked = (q @ Quaternion().slerp(correction, blend)).normalized()
            if p.name in previous_quats and previous_quats[p.name].dot(baked) < 0: baked.negate()
            previous_quats[p.name] = baked.copy()
            p.rotation_quaternion = baked
            p.keyframe_insert("location", frame=i + 1, group=p.name)
            p.keyframe_insert("rotation_quaternion", frame=i + 1, group=p.name)
    action = rig.animation_data.action
    require(action is not None and len(bpy.data.actions) == 1 and bpy.data.actions[0] == action, "new capture action is not isolated")
    action.name = str(profile["clip_name"]); action.use_fake_user = False
    # Layered action API (Blender 4.4+), legacy fallback for older supported builds.
    if hasattr(action, "layers") and action.layers:
        for layer in action.layers:
            for strip in layer.strips:
                bag = strip.channelbag(rig.animation_data.action_slot)
                if bag:
                    for curve in bag.fcurves:
                        for key in curve.keyframe_points: key.interpolation = "LINEAR"
    else:
        for curve in action.fcurves:
            for key in curve.keyframe_points: key.interpolation = "LINEAR"
    scene.frame_set(1)
    bpy.ops.object.select_all(action="DESELECT")
    for obj in scene.objects:
        if obj == rig or (obj.type == "MESH" and any(m.type == "ARMATURE" and m.object == rig for m in obj.modifiers)):
            obj.select_set(True)
    bpy.context.view_layer.objects.active = rig
    require(not args.output.exists(), "refusing to overwrite an existing output")
    with tempfile.TemporaryDirectory(prefix="space3d-retarget-", dir=args.output.parent) as temp:
        exported = Path(temp) / "export.glb"
        bpy.ops.export_scene.gltf(filepath=str(exported), export_format="GLB", use_selection=True, export_animations=True, export_animation_mode="ACTIVE_ACTIONS", export_frame_range=True, export_anim_slide_to_zero=True, export_force_sampling=True, export_apply=True)
        require(exported.is_file(), "GLB export failed")
        label_single_clip(exported, args.output, str(profile["clip_name"]), fps, steps, root["target"], expected_root)
    require(args.output.is_file(), "GLB output was not published")
    print(json.dumps({"clip": action.name, "frames": steps + 1, "fps": fps, "duration_s": steps / fps, "source_travel_target_units": list(travel * scale), "raw_endpoint_location_error": max_location_error, "raw_endpoint_rotation_radians": max_rotation_error, "loop_correction_fraction": loop, "contacts": len(contacts), "isolated_prior_actions": retired_actions}))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bvh", required=True, type=Path); parser.add_argument("--profile", required=True, type=Path)
    parser.add_argument("--rig", required=True); parser.add_argument("--output", required=True, type=Path)
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else sys.argv[1:]
    args = parser.parse_args(argv); bake(args)


if __name__ == "__main__": main()
