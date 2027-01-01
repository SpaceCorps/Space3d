"""Original synthetic rig and BVH; run with Blender --background --python-exit-code 1 --python this-file."""
import argparse
import json
from pathlib import Path
import struct
import sys
import tempfile
import bpy
from mathutils import Matrix
sys.path.insert(0, str(Path(__file__).parent))
import retarget_bvh

bpy.ops.object.select_all(action='SELECT'); bpy.ops.object.delete(use_global=False)
arm = bpy.data.armatures.new('SyntheticArmature'); rig = bpy.data.objects.new('SyntheticRig', arm)
bpy.context.collection.objects.link(rig); bpy.context.view_layer.objects.active = rig; rig.select_set(True)
bpy.ops.object.mode_set(mode='EDIT')
root = arm.edit_bones.new('pelvis'); root.head=(0,0,0); root.tail=(0,0,1)
leg = arm.edit_bones.new('leg'); leg.head=(0,0,1); leg.tail=(0,0,2); leg.parent=root
bpy.ops.object.mode_set(mode='OBJECT')
mesh = bpy.data.meshes.new('OriginalStrip'); mesh.from_pydata([(-.2,0,0),(.2,0,0),(-.2,0,2),(.2,0,2)],[],[(0,1,2),(1,3,2)]); mesh.update()
obj=bpy.data.objects.new('OriginalStrip',mesh); bpy.context.collection.objects.link(obj)
vg=obj.vertex_groups.new(name='pelvis'); vg.add([0,1],1.,'REPLACE'); vg=obj.vertex_groups.new(name='leg'); vg.add([2,3],1.,'REPLACE')
mod=obj.modifiers.new('Skin','ARMATURE'); mod.object=rig
with tempfile.TemporaryDirectory() as d:
    directory=Path(d); source=directory/'synthetic.bvh'; out=directory/'synthetic.glb'; profile=directory/'profile.json'
    source.write_text('''HIERARCHY
ROOT Hips { OFFSET 0 0 0 CHANNELS 6 Xposition Yposition Zposition Zrotation Xrotation Yrotation
JOINT Thigh { OFFSET 0 0 1 CHANNELS 3 Zrotation Xrotation Yrotation End Site { OFFSET 0 0 1 } } }
MOTION
Frames: 5
Frame Time: 0.0333333333333
0 0 0 0 0 0 0 0 0
0.1 0 0 0 0 0 0 30 0
0.2 0 0 0 0 0 0 50 0
0.3 0 0 0 0 0 0 30 0
0.4 0 0 0 0 0 0 0 0
''')
    p={'schema_version':1,'fps':30,'start_frame':0,'end_frame':4,'reference_frame':0,'source_to_target_basis':[[1,0,0],[0,1,0],[0,0,1]],'clip_name':'original-synthetic-test','mapping':{'pelvis':{'source':'Hips','mode':'orientation'},'leg':{'source':'Thigh','mode':'aim','child':'Thigh.end'}},'root':{'target':'pelvis','source':'Hips','policy':'in_place','scale':1},'loop_correction_fraction':.25}
    profile.write_text(json.dumps(p)); retarget_bvh.bake(argparse.Namespace(bvh=source,profile=profile,rig=rig.name,output=out))
    raw=out.read_bytes(); length=struct.unpack_from('<I',raw,12)[0]; gltf=json.loads(raw[20:20+length]); assert len(gltf['skins']) == 1 and len(gltf['skins'][0]['joints'])==2
    assert len(gltf['animations']) == 1 and len(gltf['animations'][0]['channels'])>=2
    assert gltf['animations'][0]['name']=='original-synthetic-test'
    assert rig.animation_data.action.name=='original-synthetic-test'
    bpy.context.scene.frame_set(3); q=rig.pose.bones['leg'].rotation_quaternion.copy(); assert abs(q.angle)>.1, 'capture has no motion'
    bpy.context.scene.frame_set(1); first=rig.pose.bones['leg'].rotation_quaternion.copy(); bpy.context.scene.frame_set(5); last=rig.pose.bones['leg'].rotation_quaternion.copy(); assert abs(first.dot(last))>.99999
    assert Matrix.Identity(3)==Matrix(p['source_to_target_basis'])
    try:
        retarget_bvh.bake(argparse.Namespace(bvh=source,profile=profile,rig=rig.name,output=out))
    except ValueError as exc:
        assert 'overwrite' in str(exc)
    else:
        raise AssertionError('overwrote output')
print('SPACE3D RETARGET SYNTHETIC PASS: emitted actual skinned GLB, captured joint motion, periodic end, no overwrite')
