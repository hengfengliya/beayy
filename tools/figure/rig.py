"""Articulation for the editable master. Alternative limbs have independent FK chains."""
from mathutils import Vector, Euler
from math import radians
import bpy


def rig_scene(scene, groups, sleeves, legs):
    data = bpy.data.armatures.new('Journal keeper')
    arm = bpy.data.objects.new('Pose',data)
    scene.collection.objects.link(arm)
    bpy.context.view_layer.objects.active = arm
    arm.select_set(True)
    arm.show_in_front = True
    data.display_type = 'STICK'
    bpy.ops.object.mode_set(mode='EDIT')

    def bone(name, head, tail, parent=None, category='Body'):
        control = data.edit_bones.new(name)
        control.head,control.tail=head,tail
        if parent: control.parent=data.edit_bones[parent]
        collection=data.collections.get(category) or data.collections.new(category)
        collection.assign(control)
        return name

    bone('Root',(0,0,0),(0,0,.445))
    bone('Spine',(0,0,.445),(0,0,.905),'Root')
    bone('Head',(0,0,1.235),(0,0,1.778),'Spine')
    bone('Wrap',(-.11,.1,.98),(-.525,.131,.84),'Spine')
    bone('Journal',(0,-.37,.60),(0,-.43,.81),'Spine','Read')
    assignments = {}
    def chain(tag,side,parts,points,labels,parent,weights):
        key = tag+('.L' if side>0 else '.R')
        for i,label in enumerate(labels):
            parent = bone(label+key,points[i],points[i+1],parent,tag)
        for obj,index in zip(parts,weights):
            assignments[obj.name]=(labels[index]+key,labels[max(0,index-1)]+key,points[index])

    for g,s,parts,pts in sleeves:
        chain(g,s,parts,pts,['Upper.','Forearm.','Hand.'],'Spine',[1,1,1]+[2]*(len(parts)-3))
    for g,s,parts,pts in legs:
        chain(g,s,parts,pts,['Thigh.','Shin.','Foot.'],'Root',[1,1]+[2]*(len(parts)-2))
    bpy.ops.object.mode_set(mode='OBJECT')
    for item in data.collections:
        item.is_visible = item.name in {'Body','Read','Stand'}
    for key,group in groups.items():
        if key in {'Steady','Change','Moon','Sun','Wide','Notes'}: continue
        for ob in group.objects:
            if ob.name in assignments:
                target,previous,joint=assignments[ob.name]
            else:
                if key in {'Head','Cap','Eyes','Sleep'}: target='Head'
                elif key=='Read': target='Journal'
                elif key in {'Phone','PhoneR'}: target='Hand.'+key+'.R'
                elif key=='ScarfTrim' or ob.name in ('Scarf end','Short end'): target='Wrap'
                else: target='Spine'
            skin=ob.vertex_groups.new(name=target)
            if ob.name.startswith(('Jacket sleeve','Trouser leg')):
                # The soft joint has continuous weights on both sides of the bend.
                proximal=ob.vertex_groups.new(name=previous)
                a=Vector(data.bones[previous].head_local)
                b=Vector(data.bones[target].tail_local)
                tangent=(b-a).normalized()
                for v in ob.data.vertices:
                    dist=(ob.matrix_world @ v.co - Vector(joint)).dot(tangent)
                    weight=max(0,min(1,.5+dist/.151))
                    skin.add([v.index],weight,'REPLACE')
                    proximal.add([v.index],1-weight,'REPLACE')
            else:
                skin.add(list(range(len(ob.data.vertices))),1,'REPLACE')
            modifier=ob.modifiers.new('Pose','ARMATURE')
            modifier.object=arm
            modifier.use_deform_preserve_volume=True
    # Head pivot is inside the jaw, matching the viewer. Pose mode remains editable.
    head=arm.pose.bones['Head']
    basis=head.bone.matrix_local.to_3x3()
    head.rotation_quaternion=(basis.inverted() @ Euler((radians(12),radians(-1),radians(2))).to_matrix() @ basis).to_quaternion()
    for key,g in groups.items():
        g.hide_render=g.hide_viewport=key not in {'Head','Eyes','Cap','Coat','Scarf','ScarfTrim','Stand','Read','Steady','Moon'}
    bpy.context.view_layer.update()
    arm.select_set(False)
    arm.show_in_front = False
    return arm
