import bpy
scene=bpy.context.scene
arm=bpy.data.objects['Pose']
print('Controls', len(arm.pose.bones))
assert set(['Wrap','Head','Spine','Root','Journal','Hand.Read.R','Hand.Phone.L','Foot.Step.L']).issubset(arm.pose.bones.keys())
assert len(bpy.data.collections)==21
print('visible:',[g.name for g in bpy.data.collections if not g.hide_render])
assert all(o.data and len(o.data.vertices)>0 for o in scene.objects if o.type=='MESH')
for obj in scene.objects:
    if obj.type!='MESH' or not obj.vertex_groups: continue
    assert all(abs(sum(g.weight for g in v.groups)-1)<1e-5 for v in obj.data.vertices),obj.name
    assert all(arm.data.bones.get(g.name) for g in obj.vertex_groups),obj.name
dg=bpy.context.evaluated_depsgraph_get()
def pt(name):
    ob=bpy.data.objects[name].evaluated_get(dg)
    return ob.matrix_world @ ob.data.vertices[0].co
for bone,part in [('Head','Glass eye'),('Hand.Read.R','Palm'),('Foot.Stand.R','Outsole')]:
    b=arm.pose.bones[bone]
    old=pt(part)
    b.rotation_mode='XYZ'; b.rotation_euler.z+=.31
    bpy.context.view_layer.update()
    moved=(old-pt(part)).length
    print(part,moved)
    assert moved>.005
print('RIG VERIFIED')
