"""Run in Blender background mode with a static GLB input and a new output file."""
import json
from pathlib import Path
import sys
import bpy
import numpy as np

source, target, ratio = sys.argv[sys.argv.index("--") + 1:]
if not bpy.app.background or Path(target).is_symlink() or Path(target).exists() or not (0 < float(ratio) < 1):
    raise ValueError("Supply a new output file and a ratio between 0 and 1")
if not all(Path(p).suffix == ".glb" for p in (source, target)):
    raise ValueError("Use lowercase .glb for input and output")
source, target = str(Path(source).resolve()), str(Path(target).resolve())
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=source)
meshes = [o for o in bpy.context.scene.objects if o.type == "MESH"]
if not meshes or bpy.data.actions or bpy.data.armatures or any(o.data.shape_keys for o in meshes):
    raise ValueError("Expected a static unrigged mesh without shape keys")

def geometry():
    vertices = []
    triangles = []
    for obj in bpy.context.scene.objects:
        if obj.type != "MESH":
            continue
        mesh = obj.data
        mesh.calc_loop_triangles()
        start = len(vertices)
        vertices.extend(tuple(obj.matrix_world @ v.co) for v in mesh.vertices)
        triangles.extend(tuple(i + start for i in t.vertices) for t in mesh.loop_triangles)
    return np.array(vertices), np.array(triangles)


original = geometry()
for obj in meshes:
    if len(obj.data.polygons) < 100:
        continue
    bpy.context.view_layer.objects.active = obj
    if obj.data.users > 1:
        obj.data = obj.data.copy()
    modifier = obj.modifiers.new("LOD", 'DECIMATE')
    modifier.ratio = float(ratio)
    modifier.use_collapse_triangulate = True
    bpy.ops.object.modifier_apply(modifier=modifier.name)
bpy.ops.export_scene.gltf(filepath=target, export_format="GLB", export_apply=True)
bpy.ops.wm.read_factory_settings(use_empty=True)
bpy.ops.import_scene.gltf(filepath=target)
candidate = geometry()
# Compare the support of both projected silhouettes in 360 directions per view.
# This measures the convex outline only. It cannot catch holes or shading changes.
size = 256
axis = np.deg2rad(np.arange(360))
directions = np.array([np.cos(axis), np.sin(axis)])
points = original[0]
scale = size / float(np.ptp(points, axis=0).max())
errors = []
for plane in ([0, 1], [1, 2], [0, 2]):
    def support(model):
        coords = model[0][np.unique(model[1])][:, plane]
        # Bound temporary matrix size on dense models.
        values = np.full(360, -np.inf)
        for start in range(0, len(coords), 4096):
            projected = coords[start:start+4096] @ directions
            values = np.maximum(values, projected.max(axis=0))
        return values * scale
    errors.append(float(np.abs(support(original) - support(candidate)).max()))
print(json.dumps({"input_triangles": len(original[1]), "output_triangles":len(candidate[1]),
                  "input_bytes": Path(source).stat().st_size,"output_bytes": Path(target).stat().st_size,
                  "max_outline_shift_px_XY_YZ_XZ": errors, "longest_axis_px":size}))
