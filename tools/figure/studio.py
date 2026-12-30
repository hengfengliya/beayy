import bpy
from mathutils import Vector

def setup(scene):
    world = bpy.data.worlds.new('Ivory studio')
    scene.world = world
    world.use_nodes = True
    sky = world.node_tree.nodes['Background']
    sky.inputs[0].default_value = (.83,.86,1,1)
    sky.inputs[1].default_value = .54
    def softbox(name, pos, energy, size, color):
        bpy.ops.object.light_add(type='AREA',location=pos)
        ob = bpy.context.object
        ob.name = name
        ob.rotation_euler = (Vector((0,0,1))-ob.location).to_track_quat('-Z','Y').to_euler()
        ob.data.energy, ob.data.shape, ob.data.size, ob.data.color = energy, 'DISK', size, color
    softbox('Key',(-3.5,-4.7,5.8),590,4,(1,.865,.71))
    softbox('Fill',(3.8,-3.5,2.2),235,3.5,(.83,.91,1))
    softbox('Edge',(2.1,2.6,3.9),720,2.8,(1,.83,.67))
    bpy.ops.object.camera_add(location=(1.88,-6.8,2.05))
    cam = bpy.context.object
    scene.camera = cam
    cam.data.type='ORTHO'
    cam.data.ortho_scale=2.31
    cam.rotation_euler = (Vector((0,0,.865))-cam.location).to_track_quat('-Z','Y').to_euler()
    scene.render.engine='CYCLES'
    scene.cycles.samples=24
    scene.cycles.use_denoising=True
    scene.cycles.max_bounces=4
    scene.render.resolution_percentage=100
    scene.render.resolution_x=scene.render.resolution_y=1200
    scene.view_settings.view_transform='AgX'
    scene.view_settings.look='AgX - Medium High Contrast'
    scene.render.film_transparent=False
    bpy.ops.mesh.primitive_plane_add(size=200,location=(0,0,-.109))
    ground=bpy.context.object
    ground.name='Cyclorama'
    backdrop=bpy.data.materials.new('Chalk')
    backdrop.diffuse_color=(.69,.63,.545,1)
    ground.data.materials.append(backdrop)
