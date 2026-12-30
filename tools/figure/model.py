"""Beayy's ceramic journal keeper. Run in Blender, in metres, Z up, facing -Y."""
from pathlib import Path
from math import cos, sin, pi, sqrt, atan2
from mathutils import Vector, Matrix
import bpy
import sys

HERE = Path(__file__).resolve().parent
OUT = Path(sys.argv[sys.argv.index('--')+1]).resolve() if '--' in sys.argv else HERE
OUT.mkdir(parents=True, exist_ok=True)
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.name = 'Beayy • Journal keeper'
groups = {}
sleeves, legs = [], []
palette = {}
tau = 2*pi
V = Vector


def linear(c):
    return tuple(((int(c[i:i+2], 16) / 255 + .055) / 1.055) ** 2.4 for i in (0, 2, 4))


def paint(name, color, rough=.74, metal=0):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    m.diffuse_color = (*linear(color), 1)
    shader = m.node_tree.nodes.get('Principled BSDF')
    shader.inputs['Base Color'].default_value = m.diffuse_color
    shader.inputs['Roughness'].default_value = rough
    shader.inputs['Metallic'].default_value = metal
    palette[name] = m
    return name


skin = paint('Bisque', 'ffca9e')
ear = paint('Apricot', 'ed9c79')
hair = paint('Espresso', '382628', .54)
hair2 = paint('Chestnut', '493031', .59)
ink = paint('Coffee', '2d1c21', .36)
milk = paint('Porcelain', 'fff9e8')
coat = paint('Oat', 'f0debb')
hem = paint('Rib', 'd6b98e')
trousers = paint('Denim', '455469')
jeans = paint('Denim cuff', '65768b')
sole = paint('Rubber', '4c3430')
boot = paint('Leather', 'a65634', .56)
saddle = paint('Saddle', '783b28', .66)
tan = paint('Cinnamon', 'c77d46', .57)
hat = paint('Cap', '264965')
accent = paint('Scarf', '679c82')
edge = paint('Weave', 'a6c7a8')
gold = paint('Brass', 'f0b452', .39, .22)
star = paint('Stardust', 'ffcf63', .49)
book = paint('Binding', '254870')
book2 = paint('Binding edge', '2d6185')
red = paint('Bookmark', 'df4930')
page = paint('Vellum', 'fff0ce')
pages = paint('Leaves', 'dfb985')
phone = paint('Phone', '4c656e', .45)
glass = paint('Glass', '253548', .24)
sun = paint('Apricot sun', 'ff9c35')
porcelain = paint('Travertine', 'e7d7bb')
base = paint('Linen', 'fff1d8')


def part(name):
    global group
    if name not in groups:
        groups[name] = bpy.data.collections.new(name)
        scene.collection.children.link(groups[name])
    group = groups[name]


def mesh(name, verts, faces, mat, smooth=True, sub=0):
    data = bpy.data.meshes.new(name)
    data.from_pydata(verts, [], faces)
    data.update()
    ob = bpy.data.objects.new(name, data)
    group.objects.link(ob)
    data.materials.append(palette[mat])
    if smooth:
        data.polygons.foreach_set('use_smooth', [True]*len(faces))
    if sub:
        modifier = ob.modifiers.new('Soften', 'SUBSURF')
        modifier.levels = modifier.render_levels = sub
    return ob


def loop_mesh(name, rings, mat, sub=0):
    n = len(rings[0])
    vertices = [p for ring in rings for p in ring]
    faces = [tuple(reversed(range(n)))]
    for i in range(len(rings)-1):
        for j in range(n):
            a, b = i*n+j, i*n+(j+1) % n
            faces.append((a,b,b+n,a+n))
    faces.append(tuple(range(len(vertices)-n, len(vertices))))
    return mesh(name, vertices, faces, mat, sub=sub)


def power(x, k):
    return abs(x)**k * (-1 if x < 0 else 1)


def lathe(name, profiles, mat, n=32, sub=1, k=1, deform=None):
    # A row is (height, X radius, Y radius, Y offset, X offset).
    rings = []
    for i, row in enumerate(profiles):
        z, rx, ry, cy, cx = (*row, 0, 0)[:5]
        ring = []
        for j in range(n):
            a = tau*j/n
            p = V((cx + rx*power(sin(a), k), cy - ry*power(cos(a), k), z))
            ring.append(deform(p,a,i) if deform else p)
        rings.append(ring)
    return loop_mesh(name,rings,mat,sub)


def oval(name, loc, radii, mat, n=16, h=10, rot=(0,0,0)):
    ob = lathe(name, [(radii[2]*sin(a), radii[0]*cos(a), radii[1]*cos(a))
                      for a in [(i/h-.5)*pi for i in range(1,h)]],mat,n,0)
    ob.location = loc
    ob.rotation_euler = rot
    return ob


def bevel(ob, radius, segments):
    if radius:
        m = ob.modifiers.new('Rolled edges', 'BEVEL')
        m.width = radius
        m.segments = segments
        m.harden_normals = True
        ob.modifiers.new('Planar faces', 'WEIGHTED_NORMAL')
    return ob


def box(name, loc, size, radius, mat, rot=(0,0,0), segments=3):
    a,b,c = (v/2 for v in size)
    ob = mesh(name, [(x*a,y*b,z*c) for z in [-1,1] for x,y in [(-1,-1),(1,-1),(1,1),(-1,1)]],
              [(3,2,1,0),(4,5,6,7),(0,1,5,4),(1,2,6,5),(2,3,7,6),(3,0,4,7)],mat)
    ob.location = loc
    ob.rotation_euler = rot
    return bevel(ob,radius,segments)


def pipe(name, pts, radius, mat, n=10, sub=1, axis=None):
    # Cross-sections follow the tangent, with independent width and depth.
    path = list(map(V,pts))
    direct = path[-1]-path[0]
    u = V(axis) if axis else V((0,1,0) if abs(direct.normalized().y)<.8 else (1,0,0))
    rings = []
    for i,p in enumerate(path):
        t = (path[min(i+1,len(path)-1)]-path[max(i-1,0)]).normalized()
        u = (u-t*u.dot(t)).normalized()
        v = t.cross(u)
        r = radius[i] if isinstance(radius,list) else radius
        a,b = r if isinstance(r,tuple) else (r,r)
        rings.append([p+u*(cos(tau*j/n)*a)+v*(sin(tau*j/n)*b) for j in range(n)])
    return loop_mesh(name,rings,mat,sub)


def line(name, pts, r, mat, n=7):
    return pipe(name,pts,[r*.65]+[r]*(len(pts)-2)+[r*.65],mat,n)


def shift(objects, origin, rotation=(0,0,0)):
    from mathutils import Euler
    tr = Matrix.Translation(origin) @ Euler(rotation).to_matrix().to_4x4()
    for ob in objects:
        ob.matrix_basis = tr @ ob.matrix_basis


def outline(name, points, depth, material, radius=0):
    n = len(points)
    vs = [(x,y,z) for y in (depth/2,-depth/2) for x,z in points]
    faces = [tuple(reversed(range(n))), tuple(range(n,2*n))]
    faces += [(j,(j+1)%n,(j+1)%n+n,j+n) for j in range(n)]
    return bevel(mesh(name,vs,faces,material),radius,3)


def twinkle(name, loc, size, mat=star, ratio=.74, r=.09):
    points = [(cos(a)*size*ratio*k,sin(a)*size*k) for i in range(8)
              for a,k in [(i*pi/4, 1 if i%2==0 else .35)]]
    ob = outline(name,points,size*.28,mat,size*r)
    ob.location = loc
    return ob


# Head. The cheeks and brow have different profiles, including in side view.
HEAD_Z = 1.345
part('Head')
face = lathe('Cheeks and jaw', [
    (-.327,.06,.08,-.039),(-.317,.146,.156,-.041),(-.280,.252,.235,-.035),
    (-.218,.325,.282,-.023),(-.148,.362,.310,-.011),(-.067,.366,.329),
    (.012,.364,.332,.004),(.122,.362,.329,.01),(.22,.321,.288,.012),
    (.293,.242,.205,.013),(.328,.13,.105,.014),(.34,.044,.04,.01)],skin,44,2,k=.91)
for s in [-1,1]:
    oval('Ear',(.363*s,-.062,-.085),(.065,.055,.088),skin,20,14)
    oval('Ear hollow',(.385*s,-.111,-.085),(.03,.012,.043),ear)
    line('Ear fold',[(.389*s,-.119,-.069),(.377*s,-.123,-.081),(.377*s,-.122,-.104)],.008,skin)
    # Short, tapered eyebrows, slightly raised at the outside.
    pipe('Brow',[(s*x,y,z) for x,y,z in [(.069,-.324,.026),(.097,-.32,.044),(.135,-.311,.049),(.17,-.298,.034)]],
         [.003,.012,.012,.002],hair,8,2)
    for x,y,z,r in [(.188,-.283,-.133,.0045),(.213,-.27,-.123,.0038),(.203,-.270,-.149,.0038)]:
        oval('Freckle',(x*s,y,z),(r,.0035,r),tan,8,6)
oval('Button nose',(0,-.325,-.115),(.031,.022,.021), 'Bisque',20,12)
pipe('Smile',[(-.039,-.314,-.173),(-.018,-.314,-.184),(.008,-.314,-.185),(.028,-.313,-.181),(.043,-.313,-.168)],
     [.002,.006,.006,.006,.002],saddle,8,2)

# The back of the hair wraps behind both ears; locks taper individually.
def hairline(p,a,i):
    p.z += .325*max(0,cos(a))**1.9 * max(0,1-i/6)
    return p
lathe('Nape',[(-.27,.205,.21,.043),(-.232,.314,.278,.04),(-.146,.366,.336,.034),
              (-.053,.386,.354,.027),(.046,.39,.364,.02),(.135,.384,.357,.012),
              (.246,.312,.29),(.299,.21,.19),(.326,.04,.04)],hair,44,1,deform=hairline)
for s in [-1,1]:
    for j in range(3):
        a = (1.53+j*.42)*s
        pipe('Tucked curl',[(sin(a+t)*x,-cos(a+t)*y+.02,z) for x,y,z,t in
            [(.336,.31,.09,.0),(.378,.356,-.01,.02*s),(.374,.341,-.124-.02*j,.12*s),(.31,.307,-.224-.018*j,.29*s)]],
             [(.039,.09),(.068,.111),(.056,.08),(.008,.01)],hair if j%2 else hair2,10,2,axis=(sin(a),-cos(a),0))
    pipe('Temple',[(s*x,y,z) for x,y,z in [(.297,-.166,.137),(.342,-.163,.084),(.343,-.136,-.017),(.352,-.093,-.106)]],
        [(.057,.063),(.093,.058),(.069,.048),(.008,.008)],hair,12,2,axis=(0,1,0))
# Sweep the fringe from one side. The tips end above the eyebrows.
for j,(points,radii) in enumerate([
    ([(-.201,-.205,.206),(-.253,-.271,.143),(-.318,-.23,.051),(-.328,-.147,-.04)], [.066,.095,.065,.004]),
    ([(-.088,-.285,.214),(-.14,-.35,.157),(-.227,-.306,.076),(-.299,-.239,.014)], [.079,.117,.08,.004]),
    ([(.089,-.267,.203),(.049,-.337,.16),(-.062,-.363,.104),(-.16,-.326,.075),(-.217,-.29,.096)], [.088,.117,.082,.048,.003]),
    ([(.116,-.276,.191),(.176,-.332,.151),(.226,-.303,.078),(.25,-.257,.005)], [.052,.10,.062,.003]),
    ([(.226,-.222,.172),(.285,-.265,.118),(.326,-.2,.049),(.327,-.161,-.027)], [.064,.084,.065,.004])]):
    pipe('Sculpted fringe',[(x,y+.021 if z>.09 else y,z+.023) for x,y,z in points],[(r*.62,r*.94) for r in radii],hair if j in [1,3] else hair2,12,2)
part('Eyes')
for s in [-1,1]:
    p = V((s*.133,-.311,-.069))
    oval('Glass eye',p,(.030,.019,.043),ink,20,14,rot=(0,0,.30*s))
    oval('Catchlight',p+V((-.005,-.02,.014)),(.0075,.006,.0085),milk,10,7)
part('Sleep')
for s in [-1,1]:
    pipe('Drowsy',[(s*x,y,z) for x,y,z in [(.092,-.321,-.077),(.113,-.317,-.088),(.143,-.312,-.091),(.164,-.304,-.085),(.175,-.297,-.075)]],
         [.003,.009,.009,.009,.003],ink,8,2)

part('Cap')
def crown(p,a,i):
    p.x += .036*(i/7)**2
    p.y += .047*(i/7)**2
    w = (.009*cos(7*a) - .010*max(0,-cos(7*a))**10)*sin(pi*(i+1)/10)
    p.x += w*sin(a)
    p.y -= w*cos(a)
    return p
lathe('Soft crown',[(.134,.378,.352),(.19,.411,.382),(.28,.408,.377),(.35,.37,.344),
    (.411,.305,.289),(.466,.202,.189),(.481,.121,.115),(.466,.049,.044),(.458,.013,.01)],hat,112,1,deform=crown)
# The ribbed turn-up has a shallow, rounded scallop on every rib.
def cuff(p,a,i):
    k = 1+.007*cos(a*65) * (1 if 1<i<7 else .22)
    p.x *= k*1.038
    p.y *= k*1.065
    return p
lathe('Knitted turn-up',[(.084,.37,.345),(.087,.416,.391),(.098,.433,.405),(.117,.437,.409),
    (.181,.434,.406),(.217,.428,.399),(.229,.42,.391),(.235,.406,.379),(.231,.393,.363)],hat,195,1,deform=cuff)
for ob in group.objects:
    ob.location.z += .039
part('Head')
# An enamel badge with a tiny, raised sprout.
badge = len(group.objects)
box('Enamel tab',(0,0,0),(.108,.019,.104),.009,coat)
pipe('Sprout stem',[(-.02,-.012,-.027),(-.01,-.013,-.008),(.004,-.013,.006),(.019,-.013,.022)],.0038,hat,6)
oval('Leaf',(.012,-.012,.01),(.014,.005,.027),hat,12,8,(0,.81,0))
oval('Leaf',(-.016,-.012,.003),(.01,.005,.018),hat,12,8,(0,-.53,0))
shift(list(group.objects)[badge:],(.309,-.321,.192),(0,0,.72))

# Everything above the neck turns as one unit.
for g in ['Head','Eyes','Sleep','Cap']:
    shift(groups[g].objects, (0,0,HEAD_Z))

part('Coat')
lathe('Padded jacket',[(.422,.160,.121),(.434,.228,.171),(.465,.252,.198),
    (.556,.257,.203),(.651,.24,.191),(.772,.211,.174),(.865,.235,.156),
    (.932,.20,.146),(.967,.126,.114),(.985,.07,.08)],coat,k=.85)
lathe('Ribbed hem',[(.413,.19,.138),(.416,.226,.169),(.428,.24,.186),
    (.462,.242,.189),(.47,.23,.178),(.477,.199,.157)],hem,k=.86)
lathe('Hood',[(.726,.089,.035,.168),(.735,.158,.072,.163),(.817,.224,.128,.135),
    (.885,.241,.15,.081),(.929,.209,.144,.034),(.982,.161,.132,.016),(1.038,.089,.08,.01)],coat)
lathe('Collar',[(.898,.114,.116),(.971,.152,.169),(1.104,.127,.13),(1.14,.08,.08)],skin)
line('Facing',[(0,-.185,.427),(0,-.208,.53),(0,-.20,.656),(0,-.17,.78),(0,-.162,.884),(0,-.157,.948)],.009,hem)
for z,y in [(.53,-.207),(.655,-.199),(.778,-.181),(.885,-.164)]:
    oval('Wood button',(0,y,z),(.021,.011,.021),tan,12,9)
    for s in [-1,1]:
        oval('Button hole',(.006*s,y-.01,z),(.003,.002,.003),saddle,7,5)
for s in [-1,1]:
    line('Welt pocket',[(x*s,y,z) for x,y,z in [(.112,-.195,.513),(.131,-.188,.55),(.166,-.165,.6),(.185,-.145,.632)]],.016,hem)
    pipe('Satchel strap',[(s*x,y,z) for x,y,z in [(.15,.237,.645),(.178,.191,.826),(.171,.05,.965),(.179,-.083,.931),(.158,-.143,.831),(.171,-.143,.715),(.216,-.101,.64),(.268,-.007,.607),(.202,.155,.588),(.131,.213,.587)]],
         (.032,.012),saddle,10,2,axis=(1,0,0))
    box('Slider',(.17*s,-.142,.767),(.066,.016,.041),.007,gold,(0,-s*.13,.43*s))
    box('Strap',(.17*s,-.151,.767),(.049,.018,.022),.007,boot,(0,-s*.13,.43*s))
# Back is visible on rotation: gussets, a flap, buckle and rolled handle.
box('Rucksack',(0,.228,.657),(.422,.20,.394),.082,saddle,segments=6)
box('Bellows',(0,.271,.654),(.404,.154,.355),.065,tan,segments=5)
box('Flap',(0,.312,.739),(.411,.122,.199),.06,boot,segments=6)
pipe('Carry handle',[(-.074,.282,.82),(-.073,.29,.904),(0,.294,.926),(.07,.294,.903),(.072,.282,.814)],(.022,.015),saddle,8,2)
box('Buckle strap',(0,.369,.644),(.075,.022,.153),.011,saddle)
box('Buckle',(0,.384,.634),(.079,.021,.069),.009,gold)
box('Buckle tongue',(0,.394,.638),(.046,.01,.039),.004,saddle)
for s in [-1,1]:
    line('Leather piping',[(s*.165,.367,.702),(s*.142,.376,.684),(s*.105,.377,.681),(s*.056,.375,.681)],.0038,tan)
    oval('Rivet',(s*.164,.36,.723),(.01,.008,.01),gold,12,8)
oval('Fastener',(0,.382,.702),(.012,.005,.012),gold)
line('Bag welt',[(-.16,.341,.542),(-.106,.353,.536),(0,.353,.532),(.106,.353,.536),(.16,.341,.542)],.005,pages)

part('Scarf')
def drape(p,a,i):
    p.z += .026*sin(a+.55)-.021*cos(a)
    return p
lathe('Wrap',[(.906,.122,.133),(.91,.217,.203),(.936,.262,.231),(.981,.272,.238),
    (1.015,.232,.213),(1.032,.182,.168)],accent,40,1,deform=drape)
def fold(p,a,i):
    p.z -= .025*sin(a+.12)+.014*cos(a)
    return p
lathe('Fold',[(.943,.161,.162),(.97,.217,.202),(.992,.263,.236),
    (1.027,.247,.243),(1.061,.224,.216),(1.084,.132,.12)],accent,40,1,deform=fold)
# A scarf blowing back in two folds, with a woven selvedge and fringe.
pipe('Scarf end',[(-.106,.122,.995),(-.228,.182,.954),(-.331,.178,.832),
    (-.427,.141,.796),(-.545,.119,.83),(-.611,.115,.846)],[(.04,.055),(.046,.079),(.025,.081),(.025,.076),(.02,.077),(.018,.073)],accent,12,2)
pipe('Short end',[(-.12,.145,.956),(-.262,.236,.94),(-.351,.225,.843),(-.372,.235,.702),(-.461,.229,.681)],(.019,.064),accent,12,2)
part('ScarfTrim')
for x,z in [(-.562,.833),(-.585,.839)]:
    line('Selvedge',[(x+.018,.105,z+.063),(x+.004,.097,z+.025),(x-.007,.097,z-.035),(x-.018,.104,z-.063)],.006,edge)
for i in range(6):
    z = .79+.022*i
    x = -.622+.005*i
    pipe('Tassel',[(x+.018,.115,z),(x-.015,.115,z+.009),(x-.046+.005*cos(i*2),.114,z+.008)],.008,accent,7)


def shoe(s):
    start = len(group.objects)
    # A single welt follows the outline of the shoe around heel and toe.
    lathe('Outsole',[(0,.091,.146,-.043),(.005,.111,.163,-.046),(.018,.116,.166,-.046),
        (.033,.116,.166,-.046),(.038,.111,.156,-.046)],sole,24,1,k=.78)
    lathe('Cream midsole',[(.024,.102,.145,-.046),(.027,.118,.168,-.046),
        (.052,.119,.169,-.046),(.068,.116,.167,-.045),(.073,.099,.151,-.042)],milk,24,1,k=.8)
    lathe('Leather upper',[(.055,.093,.141,-.046),(.059,.114,.166,-.045),(.094,.114,.161,-.043),
        (.126,.106,.151,-.041),(.137,.099,.125,-.025),(.171,.097,.11,-.006),
        (.204,.094,.097),(.211,.085,.079)],boot,24,1,k=.81)
    lathe('Ankle piping',[(.169,.088,.094),(.178,.101,.105),(.203,.102,.103),(.209,.086,.09)],saddle,20,1)
    for y,z in [(-.151,.134),(-.123,.153),(-.106,.177)]:
        line('Lace',[(-.069,y+.009,z-.006),(-.047,y-.004,z+.006),(0,y-.01,z+.009),(.047,y-.004,z+.006),(.069,y+.009,z-.006)],.009,milk)
    for side in [-1,1]:
        line('Counter',[(side*.106,.022,.077),(side*.108,-.003,.117),(side*.099,-.04,.146)],.006,tan)
    box('Pull tab',(0,.101,.187),(.033,.022,.07),.009,tan,(-.20,0,0))
    # Toe outward, rear heel up in the walking pose.
    lift = walking and s<0
    shift(list(group.objects)[start:],(s*.132,(-.108 if s>0 else .163) if walking else 0,.147 if lift else 0),
          (.57 if lift else 0,0,s*(.173 if walking else .111)))


for walking in [False,True]:
    part('Step' if walking else 'Stand')
    for s in [-1,1]:
        start = len(group.objects)
        raised = walking and s<0
        y = (-.095 if s>0 else .084) if walking else 0
        points = [(.132*s,y,.191+(.107 if raised else 0)),(.134*s,y*.87,.239+(.085 if raised else 0)),
                  (.129*s,-.073 if walking else 0,.327),(.11*s,-.039 if walking else 0,.425),(.099*s,0,.52)]
        pipe('Trouser leg',points,[.082,.089,.108,.123,.122],trousers,18,2,axis=(1,0,0))
        pipe('Rolled cuff',[(s*.133,y+t*(.58 if raised else .15 if walking else 0),.21+(.096 if raised else 0)+t)
             for t in [-.019,-.014,.0,.029,.035]],[.078,.099,.101,.102,.073],jeans,20,1,axis=(1,0,0))
        shoe(s)
        ankle = (s*.132, .097 if raised else y, .253 if raised else .14)
        toe = (s*.132, ankle[1]-.155, ankle[2]-.064)
        legs.append((group.name,s,list(group.objects)[start:],(points[-1],points[2],ankle,toe)))

# Sculpt each sleeve along its path. The knit cuff is tangent to the wrist.
def sleeve(s,elbow,wrist,tip):
    start = len(group.objects)
    shoulder = V((.199*s,.008,.818))
    e,w,t = map(V,(elbow,wrist,tip))
    d = (w-e).normalized()
    v = (t-w).normalized()
    u = (e-shoulder).normalized()
    pipe('Jacket sleeve',[shoulder-u*.065,shoulder-u*.034,shoulder+u*.027,
        shoulder.lerp(e,.64),e,e+d*.066,w-v*.06,w-v*.036,w-v*.013],
        [.026,.084,.106,.111,.108,.108,.099,.094,.071],coat,16,2,axis=(0,1,0) if abs(u.y)<.75 else (1,0,0))
    pipe('Knit cuff',[w+v*k for k in (-.047,-.041,-.027,.003,.016,.02)],
         [.065,.08,.081,.078,.073,.05],hem,16,1)
    pipe('Cuff edge',[w+v*k for k in (-.01,0,.007)], [.076,.081,.076],coat,16,1)
    sleeves.append((group.name,s,start,(shoulder,e,w,t)))

# Curved pages, stamped cover, gilt spine and a free bookmark. The normal
# of the book faces the reader. Its outer corners turn towards the reader.
part('Read')
TILT = -.89
BOOK_AT = (0,-.399,.686)
for s in [-1,1]:
    start = len(group.objects)
    box('Book cover',(.138*s,0,0),(.288,.021,.307),.009,book,segments=3)
    # Three layers, each leaf pitched a little higher at the binding.
    for j,(w,y,z) in enumerate([(.268,.019,.284),(.266,.03,.282),(.259,.042,.278)]):
        box('Page block',(s*w*.515,y,.002),(w,.012,z),.004,page if j!=1 else pages)
    for j in range(6):
        z = .10-j*.032
        x = .138 if j!=5 else .113
        line('Journal ruling',[(.041*s,.049,z),(x*s,.049,z),((2*x-.041)*s,.049,z)],.002,pages,5)
    if s>0:
        twinkle('Compass',(.142,-.013,.049),.044,gold)
        twinkle('North',(.189,-.013,.077),.016,gold)
        for z in [.112,-.102]:
            box('Gilding',(.136,-.011,z),(.185,.003,.004),.001,gold,segments=1)
    else:
        twinkle('Colophon',(-.144,-.012,.026),.027,gold)
    shift(list(group.objects)[start:],(0,0,0),(0,0,.394*s))
box('Spine',(0,.012,0),(.038,.052,.308),.016,book2)
for z in [-.124,-.098,.098,.124]:
    box('Headband',(0,.012,z),(.039,.054,.008),.003,gold,segments=2)
pipe('Bookmark',[(-.037,.039,-.095),(-.04,.037,-.149),(-.067,.03,-.189),(-.055,.012,-.235)],(.019,.004),red,8,2,axis=(1,0,0))
shift(list(group.objects), BOOK_AT, (TILT,0,0))
for s in [-1,1]:
    # Palms wrap around the lower fore-edge; fingers lie on the outside.
    sleeve(s,(s*.296,-.089,.563),(s*.263,-.259,.588),(s*.242,-.326,.613))
    oval('Palm',(s*.252,-.301,.614),(.058,.072,.065),skin,18,12)
    for j in range(3):
        y = -.355+j*.022
        z = .641-j*.023
        pipe('Finger',[(s*.27,y+.04,z+.012),(s*.256,y+.024,z+.005),(s*.218,y-.003,z-.004),
                       (s*(.186+j*.009),y-.019,z-.004),(s*(.174+j*.009),y-.024,z-.002)],
             [.012,.023,.021,.019,.004],skin,9,2)
    pipe('Thumb',[(s*.27,-.286,.618),(s*.26,-.267,.647),(s*.246,-.286,.694),(s*.215,-.298,.709),(s*.21,-.299,.712)],
         [.022,.034,.028,.021,.004],skin,10,2)

# The hand supporting a phone can also be combined with the raised arm.
def device():
    box('Phone case',(0,0,0),(.163,.035,.284),.016,phone,segments=5)
    box('Display',(0,.017,0),(.146,.008,.262),.004,glass)
    box('Camera island',(.046,-.019,.103),(.057,.012,.057),.006,glass)
    oval('Lens',(.049,-.024,.105),(.019,.009,.019),ink)
    oval('Lens flare',(.044,-.033,.111),(.006,.003,.006),milk,9,6)
    twinkle('Mark',(0,-.018,-.006),.021,edge)

for single in [False,True]:
    part('PhoneR' if single else 'Phone')
    dx = -.137 if single else 0
    device()
    shift(list(group.objects),(dx,-.365,.74),(-.403,0,-.31 if single else 0))
    for s in ([-1] if single else [-1,1]):
        h = dx+s*.091
        sleeve(s,(s*.288,-.084,.569),(h+s*.049,-.266,.622),(h,-.314,.667))
        oval('Hand',(h,-.315,.66),(.057,.057,.072),skin,16,12,(0,s*.39,0))
        for j in range(3):
            z = .718-j*.034
            y = -.373+j*.014+(.014 if single else 0)
            pipe('Grip',[(h+s*.028,y+.068,z),(h+s*.021,y+.006,z),(h-s*.005,y-.018,z),
                 (h-s*.039,y-.027,z+.003),(h-s*.045,y-.025,z+.004)],[.012,.024,.021,.018,.004],skin,9,1)
        pipe('Thumb',[(h,-.299,.651),(h-s*.028,-.282,.68),(h-s*.038,-.305,.727),(h-s*.061,-.318,.74)],
             [.032,.031,.026,.006],skin,10,2)

for s in [-1,1]:
    part('Relax' if s>0 else 'Drop')
    sleeve(s,(s*.282,.008,.659),(s*.31,-.048,.464),(s*.292,-.065,.396))
    oval('Hand',(s*.301,-.064,.408),(.06,.069,.083),skin,18,12)
    oval('Thumb',(s*.27,-.12,.427),(.028,.032,.051),skin,12,9,(.61,.32*s,0))
    for j in range(3):
        oval('Finger',(s*.299,-.023-.037*j,.376),(.053,.027,.054),skin,12,8,(0,-.16*s,0))

part('Lift')
sleeve(1,(.371,-.034,.685),(.508,-.132,.858),(.552,-.175,.925))
oval('Open palm',(.554,-.167,.905),(.082,.067,.052),skin,18,12,(0,-.34,-.15))
for j in range(4):
    y = -.219+.034*j
    x = [.635,.662,.656,.637][j]
    z = [.969,.985,.979,.963][j]
    pipe('Open fingers',[(.549,y,.903),(.592,y,.911),(x-.021,y-.009,z-.044),(x,y-.013,z-.011),(x,y-.012,z)],
         [.018,.026,.021,.019,.005],skin,9,2)
pipe('Thumb',[(.524,-.174,.888),(.527,-.226,.912),(.553,-.255,.931),(.579,-.255,.955),(.582,-.254,.963)],
     [.03,.034,.027,.021,.005],skin,10,2)

# A folded paper plane and two notes orbit the outstretched hand.
part('Wide')
wings = [(-.153,.0,-.027),(.157,.0,.053),(-.121,-.134,-.012),(-.121,.134,-.012),(-.118,0,-.083)]
for j,(a,b,c) in enumerate([(1,0,2),(1,3,0),(0,1,4)]):
    ob=mesh('Paper plane',[wings[q] for q in (a,b,c)],[(0,1,2)],milk if j==0 else pages if j==2 else page,False)
    ob.modifiers.new('Paper','SOLIDIFY').thickness=.008
    bevel(ob,.003,2)
shift(list(group.objects),(.642,-.199,1.157),(.42,-.063,-.29))
part('Notes')
for i,(x,y,z,ang,c) in enumerate([(-.635,.203,1.151,-.34,book2),(.618,.19,1.436,.37,red)]):
    start=len(group.objects)
    box('Note',(0,0,0),(.126,.021,.14),.01,c)
    for j in range(2):
        box('Line',(-.012*j,-.011,.015-j*.028),(.075-.021*j,.004,.009),.002,page,segments=1)
    shift(list(group.objects)[start:],(x,y,z),(.22,ang,.14-i*.39))

# Stacked slip-cast discs, a warm rim and cut-through crescent.
for variable in [False,True]:
    part('Change' if variable else 'Steady')
    discs = [(.562,.069,.00,.01),(.495,.069,.047,.028),(.428,.069,-.044,-.011)] if variable else [(.515,.100,0,0)]
    top = 0
    for i,(r,h,x,y) in enumerate(discs[::-1]):
        d=lathe('Turned pedestal',[(top-h,r-.05,r-.05),(top-h+.005,r-.014,r-.014),(top-h+.016,r,r),
            (top-.016,r,r),(top-.004,r-.011,r-.011),(top,r-.034,r-.034),(top,r*.63,r*.63),(top,r*.075,r*.075)],
            base if i!=1 else porcelain,56,1)
        d.location.xy=(x,y)
        top -= h
    d=lathe('Foot ring',[(top-.006,r-.046,r-.046),(top-.005,r-.032,r-.032),(top+.002,r-.022,r-.022),
           (top+.010,r-.017,r-.017),(top+.011,r-.032,r-.032)],tan,56,1)
    d.location.xy=(x,y)
part('Moon')
a=1.02
r=.164
d=.075
ry=sqrt(r*r+d*d-2*d*r*cos(a))
b=atan2(r*sin(a),r*cos(a)-d)
outer=[(r*cos(t), r*sin(t)) for t in [a+(tau-2*a)*j/40 for j in range(41)]]
inner=[(d+ry*cos(t), ry*sin(t)) for t in [tau-b-(tau-2*b)*j/40 for j in range(1,40)]]
crescent = outline('Waxing crescent',outer+inner,.059,star,.012)
crescent.location=(-.675,.039,1.555)
crescent.rotation_euler=(.029,.36,-.15)
twinkle('Evening star',(-.547,.031,1.554),.051)
twinkle('Evening star',(-.75,.042,1.271),.034)
twinkle('Evening star',(.564,.106,1.742),.053)
twinkle('Evening star',(.692,.072,1.638),.022)
part('Sun')
oval('Solar disc',(-.675,.039,1.555),(.125,.083,.125),sun,32,20)
for i in range(9):
    a=tau*(i+.5)/9
    pipe('Ray',[(-.675+cos(a)*k,.039,1.549+sin(a)*k) for k in [.147,.152,.187,.206]],
         [.006,.016,.014,.004],gold,10,1)
twinkle('Sun star',(.521,.081,1.712),.04,gold)

sys.path.insert(0, str(HERE))
from bake import bake, blush
blush(face.data,palette[skin].diffuse_color[:3],linear('ff6252'))
m=palette[skin].copy()
m.name='Blush'
t=m.node_tree.nodes.new('ShaderNodeVertexColor')
t.layer_name='Tint'
m.node_tree.links.new(t.outputs[0],m.node_tree.nodes.get('Principled BSDF').inputs['Base Color'])
face.data.materials[0]=m

if __name__ == '__main__':
    from rig import rig_scene
    from studio import setup
    bake(groups,OUT/'keeper.glb')
    limbs = []
    for i,(tag,s,start,pts) in enumerate(sleeves):
        end = sleeves[i+1][2] if i+1<len(sleeves) and sleeves[i+1][0]==tag else None
        limbs.append((tag,s,list(groups[tag].objects)[start:end],pts))
    rig = rig_scene(scene,groups,limbs,legs)
    setup(scene)
    for area in bpy.context.screen.areas:
        if area.type=='VIEW_3D':
            space=area.spaces.active
            space.region_3d.view_perspective='CAMERA'
            space.region_3d.view_camera_zoom=12
            space.shading.color_type='MATERIAL'
            space.shading.light='STUDIO'
            space.overlay.show_overlays=False
    bpy.ops.object.select_all(action='DESELECT')
    bpy.context.view_layer.objects.active = rig
    bpy.context.preferences.filepaths.save_version=0
    bpy.ops.wm.save_as_mainfile(filepath=str(OUT/'Keeper.blend'),compress=True)
    if '--portrait' in sys.argv:
        scene.render.filepath=str(OUT/'Keeper.png')
        bpy.ops.render.render(write_still=True)
