"""Original synthetic rig and BVH; run with Blender --background --python-exit-code 1 --python this-file."""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import sys
import tempfile
import bpy
from mathutils import Matrix, Vector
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
# Real prior target animation: one unlinked fake-user action and another active fake-user
# action, with a different duration and dramatic root motion. Blender 4.3 ACTIVE_ACTIONS
# previously gathered stale channels from these datablocks despite animation_data_clear().
for name, travel in [('PriorOrphan', -8.), ('PriorActive', 12.)]:
    p=rig.pose.bones['pelvis']; p.location=(0,0,0); p.keyframe_insert('location',frame=1)
    p.location=(travel,0,0); p.keyframe_insert('location',frame=31)
    prev=rig.animation_data.action; prev.name=name; prev.use_fake_user=True
    if name == 'PriorOrphan': rig.animation_data_clear()
assert len(bpy.data.actions)>=2
with tempfile.TemporaryDirectory() as d:
    directory=Path(d); source=directory/'synthetic.bvh'; out=directory/'synthetic.glb'; profile=directory/'profile.json'
    source_blend=directory/'preanimated.blend'; bpy.ops.wm.save_as_mainfile(filepath=str(source_blend)); original_hash=hashlib.sha256(source_blend.read_bytes()).hexdigest()
    bpy.ops.wm.open_mainfile(filepath=str(source_blend)); rig=bpy.data.objects['SyntheticRig']; assert len(bpy.data.actions)>=2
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
    p={'schema_version':1,'fps':30,'start_frame':0,'end_frame':4,'reference_frame':0,'source_to_target_basis':[[1,0,0],[0,1,0],[0,0,1]],'clip_name':'original-synthetic-test','mapping':{'pelvis':{'source':'Hips','mode':'orientation'},'leg':{'source':'Thigh','mode':'aim','child':'Thigh.end'}},'root':{'target':'pelvis','source':'Hips','policy':'preserve','scale':1},'loop_correction_fraction':0}
    profile.write_text(json.dumps(p)); retarget_bvh.bake(argparse.Namespace(bvh=source,profile=profile,rig=rig.name,output=out))
    raw=out.read_bytes(); length=struct.unpack_from('<I',raw,12)[0]; gltf=json.loads(raw[20:20+length]); assert len(gltf['skins']) == 1 and len(gltf['skins'][0]['joints'])==2
    assert len(gltf['animations']) == 1 and len(gltf['animations'][0]['channels'])>=2
    assert gltf['animations'][0]['name']=='original-synthetic-test'
    assert rig.animation_data.action.name=='original-synthetic-test' and len(bpy.data.actions)==1
    assert hashlib.sha256(source_blend.read_bytes()).hexdigest()==original_hash, 'source .blend was changed'
    # Inspect actual binary root translation, not Blender's action or accessor metadata.
    channel=next(c for c in gltf['animations'][0]['channels'] if gltf['nodes'][c['target']['node']]['name']=='pelvis' and c['target']['path']=='translation')
    sampler=gltf['animations'][0]['samplers'][channel['sampler']]
    def sample_offset(index, width, row):
        a=gltf['accessors'][index]; v=gltf['bufferViews'][a['bufferView']]
        return 28+length+v.get('byteOffset',0)+a.get('byteOffset',0)+row*v.get('byteStride',width*4)
    count=gltf['accessors'][sampler['input']]['count']
    value_count=gltf['accessors'][sampler['output']]['count']
    start_xyz=struct.unpack_from('<3f',raw,sample_offset(sampler['output'],3,0))
    end_xyz=struct.unpack_from('<3f',raw,sample_offset(sampler['output'],3,value_count-1))
    assert abs(end_xyz[0]-start_xyz[0]-.4)<1e-4, 'old root travel leaked into exported GLB'
    assert abs(struct.unpack_from('<f',raw,sample_offset(sampler['input'],1,count-1))[0]-4/30)<1e-5
    # Corrupted/truncated exported timestamps must fail before publishing, even though
    # accessor metadata and other channel data still describe the new action.
    stale=bytearray(raw); struct.pack_into('<f',stale,sample_offset(sampler['input'],1,count-1),.1)
    stale_path=directory/'truncated.glb'; stale_path.write_bytes(stale); rejected=directory/'must-not-publish.glb'
    try:
        retarget_bvh.label_single_clip(stale_path,rejected,'rejected',30,4,'pelvis',[Vector((i*.1,0,0)) for i in range(5)])
    except ValueError as exc:
        assert 'stale or truncated' in str(exc), str(exc)
    else:
        raise AssertionError('stale channel was accepted')
    assert not rejected.exists()
    # A prior action with identical duration must not pass just because every timestamp matches.
    wrong_root=bytearray(raw); struct.pack_into('<f',wrong_root,sample_offset(sampler['output'],3,value_count-1),end_xyz[0]+2.)
    wrong_path=directory/'wrong-root.glb'; wrong_path.write_bytes(wrong_root)
    try:
        retarget_bvh.label_single_clip(wrong_path,rejected,'rejected',30,4,'pelvis',[Vector((i*.1,0,0)) for i in range(5)])
    except ValueError as exc:
        assert 'root translation disagrees' in str(exc), str(exc)
    else:
        raise AssertionError('stale root values with valid timestamps were accepted')
    assert not rejected.exists()
    # A *second* capture into the same unsaved session must isolate the previous new action too.
    p['clip_name']='original-synthetic-loop'; p['root']['policy']='in_place'; p['loop_correction_fraction']=.25
    profile.write_text(json.dumps(p)); loop_path=directory/'loop.glb'
    retarget_bvh.bake(argparse.Namespace(bvh=source,profile=profile,rig=rig.name,output=loop_path))
    assert len(bpy.data.actions)==1 and rig.animation_data.action.name=='original-synthetic-loop'
    assert hashlib.sha256(source_blend.read_bytes()).hexdigest()==original_hash
    bpy.context.scene.frame_set(3); q=rig.pose.bones['leg'].rotation_quaternion.copy(); assert abs(q.angle)>.1, 'capture has no motion'
    bpy.context.scene.frame_set(1); first=rig.pose.bones['leg'].rotation_quaternion.copy(); bpy.context.scene.frame_set(5); last=rig.pose.bones['leg'].rotation_quaternion.copy(); assert abs(first.dot(last))>.99999
    assert Matrix.Identity(3)==Matrix(p['source_to_target_basis'])
    try:
        retarget_bvh.bake(argparse.Namespace(bvh=source,profile=profile,rig=rig.name,output=out))
    except ValueError as exc:
        assert 'overwrite' in str(exc)
    else:
        raise AssertionError('overwrote output')
print('SPACE3D RETARGET STALE-ACTION REGRESSION PASS: preanimated source and fake-user actions isolated, verified new root travel/all binary frame ranges, truncated channel refused, repeat loop baked, source unchanged, no overwrite')
