"""Bake short-range occlusion into vertex colours and export interchangeable parts."""
from mathutils.bvhtree import BVHTree
from mathutils import Vector
from math import pi, cos, sin, sqrt, exp
from collections import defaultdict
import bpy

# Keep variable materials separate. All other clay colours can share a draw call.
WHITE = (1.,1.,1.)
INTERCHANGEABLE = {'Cap', 'Scarf', 'Leather', 'Saddle', 'Cinnamon'}
COMMON = {'Coat', 'Scarf', 'ScarfTrim', 'Head', 'Cap'}


def cheek(p):
    return .61 * exp(-((abs(p.x)-.214)/.075)**2-((p.z+.138)/.055)**2) if p.y<-.1 else 0


def blush(mesh, skin, peach):
    attr = mesh.color_attributes.new(name='Tint', type='BYTE_COLOR', domain='POINT')
    for vertex, item in zip(mesh.vertices,attr.data):
        k = cheek(vertex.co)
        item.color = (*[a+(b-a)*k for a,b in zip(skin,peach)],1)


def bake(groups, output):
    graph = bpy.context.evaluated_depsgraph_get()
    layers = {}
    for name, collection in groups.items():
        layers[name] = defaultdict(list)
        for obj in collection.objects:
            # Keep the dense cheek mesh for the soft painted blush.
            for mod in obj.modifiers:
                if mod.type=='SUBSURF' and obj.name!='Cheeks and jaw':
                    mod.levels = min(mod.levels,1)
    bpy.context.view_layer.update()
    for name, collection in groups.items():
        for ob in collection.objects:
            evaluated = ob.evaluated_get(graph)
            me = evaluated.data
            mat = me.materials[0]
            control = mat.name if mat.name in INTERCHANGEABLE and name in (
                'Stand','Step','Cap','Scarf','ScarfTrim') else ('Polish' if mat.name in ('Glass','Coffee','Brass') else 'Clay')
            rgb = WHITE if control in INTERCHANGEABLE else mat.diffuse_color[:3]
            mw = evaluated.matrix_world
            rotation = mw.to_3x3()
            vs = [mw @ v.co for v in me.vertices]
            normals = [(rotation @ v.normal).normalized() for v in me.vertices]
            faces = [tuple(p.vertices) for p in me.polygons]
            colors = [rgb]*len(vs)
            if ob.name=='Cheeks and jaw':
                colors=[c.color[:3] for c in me.color_attributes['Tint'].data]
            layers[name][control].append((vs,faces,normals,colors))

    def collider(names):
        allv,allf=[],[]
        for key in sorted(names):
            for parts in layers[key].values():
                for vs,fs,_,_ in parts:
                    start=len(allv)
                    allv.extend(vs)
                    allf.extend(tuple(start+i for i in f) for f in fs)
        return BVHTree.FromPolygons(allv,allf)

    # Cosine-weighted hemisphere, oriented along each vertex normal.
    rays = []
    for i in range(20):
        u=(i+.5)/20
        phi=2*pi*i*.618033989
        rays.append(Vector((sqrt(u)*cos(phi),sqrt(u)*sin(phi),sqrt(1-u))))
    axis = Vector((0,0,1))
    def ambient(pos, normal, tree):
        if normal.length_squared<.9:
            return 1
        q = axis.rotation_difference(normal)
        origin = pos+normal*.0012
        shade=0
        for ray in rays:
            dist = tree.ray_cast(origin,q @ ray,.136)[3]
            if dist is not None:
                shade += (1-dist/.136)**1.4
        return max(.27, 1-1.06*shade/len(rays))

    # A separate scene avoids modifying or exporting the editable rig.
    run = bpy.data.scenes.new('Export')
    paths = {}
    def shader(name):
        if name in paths:
            return paths[name]
        m=bpy.data.materials.new('Runtime'+name)
        m.use_nodes=True
        nodes=m.node_tree.nodes
        bs=nodes.get('Principled BSDF')
        bs.inputs['Roughness'].default_value=.34 if name=='Polish' else .78
        vertex=nodes.new('ShaderNodeVertexColor')
        vertex.layer_name='Tint'
        m.node_tree.links.new(vertex.outputs[0],bs.inputs['Base Color'])
        paths[name]=m
        return m
    shared = collider(COMMON)
    for name,pieces in layers.items():
        tree = shared if name in COMMON else collider((COMMON if name not in ('Sun','Moon','Wide','Notes','Change','Steady') else set()) | {name})
        vertices,faces,colours,indices,materials = [],[],[],[],[]
        for channel, chunks in pieces.items():
            materials.append(shader(channel))
            for vs,fs,ns,cs in chunks:
                start=len(vertices)
                vertices.extend(vs)
                faces.extend(tuple(start+i for i in f) for f in fs)
                indices.extend([len(materials)-1]*len(fs))
                for p,n,c in zip(vs,ns,cs):
                    ao=ambient(p,n,tree)
                    colours.append((c[0]*ao**.84,c[1]*ao**.99,c[2]*ao,1))
        me=bpy.data.meshes.new(name)
        me.from_pydata(vertices,[],faces)
        me.update()
        for mat in materials: me.materials.append(mat)
        me.polygons.foreach_set('material_index', indices)
        me.polygons.foreach_set('use_smooth',[True]*len(faces))
        tint=me.color_attributes.new(name='Tint',type='BYTE_COLOR',domain='POINT')
        for vert,c in zip(tint.data,colours): vert.color=c
        ob=bpy.data.objects.new(name,me)
        run.collection.objects.link(ob)

    source = bpy.context.window.scene
    bpy.context.window.scene=run
    bpy.ops.export_scene.gltf(filepath=str(output),export_format='GLB',use_active_scene=True,
        export_texcoords=False,export_animations=False,export_skins=False,export_yup=True,
        export_vertex_color='ACTIVE',export_materials='EXPORT')
    bpy.context.window.scene=source
    for ob in list(run.objects): bpy.data.objects.remove(ob,do_unlink=True)
    bpy.data.scenes.remove(run)
    for ob in (o for g in groups.values() for o in g.objects):
        for m in ob.modifiers:
            if m.type=='SUBSURF': m.levels=m.render_levels
