import json
import math
import sys

import bmesh
import bpy
from mathutils import Vector

args = json.loads(sys.argv[sys.argv.index('--') + 1])
FONTS = 'M:/ufyt-film/fonts/'
LANG = args.get('lang', 'ja')
MUSIC = args.get('mode', 'music') == 'music'
WIDE = args.get('layout', 'wide') == 'wide'
PRESSED = args.get('pressed', False)

AMBER = args.get('amber', (1.0, 0.44, 0.12))
WARM = args.get('warm', (1.0, 0.66, 0.33))
BLUE = args.get('blue', (0.05, 0.19, 1.0))
ICE = args.get('ice', (0.34, 0.58, 1.0))

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.engine = 'CYCLES'
scene.cycles.device = 'CPU'
scene.render.threads_mode = 'FIXED'
scene.render.threads = args.get('threads', 22)
scene.cycles.samples = args.get('samples', 64)
scene.cycles.use_denoising = True
scene.cycles.denoiser = 'OPENIMAGEDENOISE'
scene.cycles.max_bounces = 8
scene.cycles.glossy_bounces = 5
scene.cycles.sample_clamp_indirect = 8

W, H = (24.0, 9.6) if WIDE else (7.8, 7.4)
PX = 100 if WIDE else 150
TOP = H / 2
scene.render.resolution_x = int(W * PX)
scene.render.resolution_y = int(H * PX)
scene.render.resolution_percentage = int(round(args.get('scale', 0.5) * 100))
if args.get('stage'):
    half = 7.2 / W
    scene.render.use_border = True
    scene.render.use_crop_to_border = True
    scene.render.border_min_x, scene.render.border_max_x = 0.5 - half, 0.5 + half
    scene.render.border_min_y, scene.render.border_max_y = 1 - 9.0 / H, 1.0
scene.view_settings.view_transform = args.get('view', 'AgX')
if args.get('look'):
    scene.view_settings.look = args['look']
scene.view_settings.exposure = args.get('exposure', 0.0)
scene.render.image_settings.file_format = 'PNG'
scene.render.image_settings.color_depth = '16'

world = bpy.data.worlds.new('w')
scene.world = world
world.use_nodes = True
world.node_tree.nodes['Background'].inputs[0].default_value = (0.55, 0.6, 0.7, 1)
world.node_tree.nodes['Background'].inputs[1].default_value = args.get('ambient', 0.02)


def material(name):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    nodes = mat.node_tree.nodes
    return mat, nodes, mat.node_tree.links, next(n for n in nodes if n.type == 'BSDF_PRINCIPLED')


def node(nodes, kind, operation=None, **values):
    made = nodes.new(kind)
    if operation:
        made.operation = operation
    for key, value in values.items():
        made.inputs[int(key[1:]) if key[1:].isdigit() else key.replace('_', ' ')].default_value = value
    return made


def turned(center):
    mat, n, l, b = material('turned')
    geo = n.new('ShaderNodeNewGeometry')
    offset = node(n, 'ShaderNodeVectorMath', 'SUBTRACT', i1=(center[0], center[1], 0))
    l.new(geo.outputs['Position'], offset.inputs[0])
    flat = node(n, 'ShaderNodeVectorMath', 'MULTIPLY', i1=(1, 1, 0))
    l.new(offset.outputs[0], flat.inputs[0])
    radius = node(n, 'ShaderNodeVectorMath', 'LENGTH')
    l.new(flat.outputs[0], radius.inputs[0])
    cross = node(n, 'ShaderNodeVectorMath', 'CROSS_PRODUCT', i1=(0, 0, 1))
    l.new(flat.outputs[0], cross.inputs[0])
    unit = node(n, 'ShaderNodeVectorMath', 'NORMALIZE')
    l.new(cross.outputs[0], unit.inputs[0])
    l.new(unit.outputs[0], b.inputs['Tangent'])

    drift = n.new('ShaderNodeTexNoise')
    drift.noise_dimensions = '1D'
    drift.inputs['Scale'].default_value = 2.2
    drift.inputs['Detail'].default_value = 9
    drift.inputs['Roughness'].default_value = 0.72
    l.new(radius.outputs['Value'], drift.inputs['W'])

    pitch = node(n, 'ShaderNodeMath', 'MULTIPLY', i1=args.get('pitch', 9.0))
    l.new(radius.outputs['Value'], pitch.inputs[0])
    wave = node(n, 'ShaderNodeMath', 'PINGPONG', i1=0.5)
    l.new(pitch.outputs[0], wave.inputs[0])
    cut = node(n, 'ShaderNodeMapRange', From_Min=0.0, From_Max=0.16)
    l.new(wave.outputs[0], cut.inputs['Value'])
    mix = node(n, 'ShaderNodeMath', 'MULTIPLY_ADD', i1=args.get('drift', 0.5))
    l.new(drift.outputs[0], mix.inputs[0])
    l.new(cut.outputs['Result'], mix.inputs[2])
    bump = node(n, 'ShaderNodeBump', Distance=0.014)
    fade = node(n, 'ShaderNodeMapRange', From_Min=args.get('fade0', 2.2), From_Max=args.get('fade1', 7.0), To_Min=args.get('bump', 0.4), To_Max=args.get('bump_far', 0.05))
    fade.interpolation_type = 'SMOOTHSTEP'
    l.new(radius.outputs['Value'], fade.inputs['Value'])
    l.new(fade.outputs['Result'], bump.inputs['Strength'])
    l.new(mix.outputs[0], bump.inputs['Height'])
    l.new(bump.outputs[0], b.inputs['Normal'])
    rough = node(n, 'ShaderNodeMapRange', To_Min=args.get('rough', 0.34) - 0.1, To_Max=args.get('rough', 0.34) + 0.14)
    l.new(drift.outputs[0], rough.inputs['Value'])
    l.new(rough.outputs['Result'], b.inputs['Roughness'])
    tone = args.get('tone', 0.085)
    b.inputs['Base Color'].default_value = (tone, tone * 1.01, tone * 1.06, 1)
    b.inputs['Metallic'].default_value = 1
    b.inputs['Anisotropic'].default_value = args.get('aniso', 0.9)
    return mat


def satin(name, color, rough, aniso=0.0, metallic=1.0, coat=0.0):
    mat, n, l, b = material(name)
    b.inputs['Base Color'].default_value = (*color, 1)
    b.inputs['Roughness'].default_value = rough
    b.inputs['Metallic'].default_value = metallic
    b.inputs['Anisotropic'].default_value = aniso
    b.inputs['Coat Weight'].default_value = coat
    return mat


def machined(name, color, rough, grain=0.16, turn=0.0):
    mat, n, l, b = material(name)
    coord = n.new('ShaderNodeTexCoord')
    mapping = n.new('ShaderNodeMapping')
    mapping.inputs['Rotation'].default_value = (0, 0, turn)
    mapping.inputs['Scale'].default_value = (0.9, 62, 1)
    noise = n.new('ShaderNodeTexNoise')
    noise.inputs['Scale'].default_value = 1
    noise.inputs['Detail'].default_value = 5
    noise.inputs['Roughness'].default_value = 0.65
    l.new(coord.outputs['Object'], mapping.inputs['Vector'])
    l.new(mapping.outputs[0], noise.inputs['Vector'])
    spread = node(n, 'ShaderNodeMapRange', From_Min=0.3, From_Max=0.7, To_Min=rough - grain, To_Max=rough + grain)
    l.new(noise.outputs[0], spread.inputs['Value'])
    l.new(spread.outputs['Result'], b.inputs['Roughness'])
    shade = n.new('ShaderNodeMix')
    shade.data_type = 'RGBA'
    shade.inputs['A'].default_value = (*[c * 0.8 for c in color], 1)
    shade.inputs['B'].default_value = (*color, 1)
    l.new(spread.outputs['Result'], shade.inputs['Factor'])
    hard = node(n, 'ShaderNodeMapRange', From_Min=0.3, From_Max=0.7)
    l.new(noise.outputs[0], hard.inputs['Value'])
    l.new(hard.outputs['Result'], shade.inputs['Factor'])
    l.new(shade.outputs['Result'], b.inputs['Base Color'])
    bump = node(n, 'ShaderNodeBump', Strength=0.05, Distance=0.004)
    l.new(noise.outputs[0], bump.inputs['Height'])
    l.new(bump.outputs[0], b.inputs['Normal'])
    b.inputs['Metallic'].default_value = 1
    b.inputs['Anisotropic'].default_value = 0.45
    return mat


def bounds(obj):
    bpy.context.view_layer.update()
    corners = [obj.matrix_world @ Vector(c) for c in obj.bound_box]
    return min(c.x for c in corners), max(c.x for c in corners), min(c.y for c in corners), max(c.y for c in corners)


def word(item, depth, bevel, face, side):
    curve = bpy.data.curves.new('word', 'CURVE')
    curve.dimensions = '2D'
    curve.fill_mode = 'BOTH'
    for ring in item['rings']:
        spline = curve.splines.new('POLY')
        spline.points.add(len(ring) - 1)
        for point, (x, y) in zip(spline.points, ring):
            point.co = (x, y, 0, 1)
        spline.use_cyclic_u = True
    curve.extrude = depth / 2 - bevel
    curve.bevel_depth = bevel
    curve.bevel_resolution = 2
    obj = bpy.data.objects.new('word', curve)
    scene.collection.objects.link(obj)
    bpy.ops.object.select_all(action='DESELECT')
    obj.select_set(True)
    bpy.context.view_layer.objects.active = obj
    bpy.ops.object.convert(target='MESH')
    obj = bpy.context.object
    obj.data.materials.clear()
    obj.data.materials.append(side)
    obj.data.materials.append(face)
    for poly in obj.data.polygons:
        poly.material_index = 1 if poly.normal.z > 0.9 else 0
    obj.location.z = depth / 2
    return obj


def place(obj, x=None, left=None, right=None, y=0.0):
    x0, x1, y0, y1 = bounds(obj)
    if left is not None:
        obj.location.x += left - x0
    elif right is not None:
        obj.location.x += right - x1
    else:
        obj.location.x += x - (x0 + x1) / 2
    obj.location.y += y - (y0 + y1) / 2


def prism(points, z0, z1, name):
    bm = bmesh.new()
    low = [bm.verts.new((x, y, z0)) for x, y in points]
    high = [bm.verts.new((x, y, z1)) for x, y in points]
    bm.faces.new(list(reversed(low)))
    bm.faces.new(high)
    for i in range(len(points)):
        j = (i + 1) % len(points)
        bm.faces.new((low[i], low[j], high[j], high[i]))
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    mesh = bpy.data.meshes.new(name)
    bm.to_mesh(mesh)
    obj = bpy.data.objects.new(name, mesh)
    scene.collection.objects.link(obj)
    return obj


def chamfered(x0, y0, x1, y1, c):
    return [(x0 + c, y0), (x1 - c, y0), (x1, y0 + c), (x1, y1 - c), (x1 - c, y1), (x0 + c, y1), (x0, y1 - c), (x0, y0 + c)]


def carve(target, cutter):
    mod = target.modifiers.new('cut', 'BOOLEAN')
    mod.operation = 'DIFFERENCE'
    mod.solver = 'EXACT'
    mod.object = cutter
    bpy.context.view_layer.objects.active = target
    bpy.ops.object.modifier_apply(modifier=mod.name)
    bpy.data.objects.remove(cutter)


def area(name, loc, target, size, size_y, power, color, spread=180):
    lamp = bpy.data.lights.new(name, 'AREA')
    lamp.spread = math.radians(spread)
    lamp.energy = power
    lamp.color = color
    lamp.shape = 'RECTANGLE'
    lamp.size = size
    lamp.size_y = size_y
    obj = bpy.data.objects.new(name, lamp)
    scene.collection.objects.link(obj)
    obj.location = loc
    obj.rotation_euler = (Vector(target) - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
    return obj


def keycap(x, y, size, base):
    drop = 0.27 if PRESSED else 0.0
    bm = bmesh.new()
    rings = []
    for half, z in ((0.5, 0.0), (0.5, 0.1), (0.4, 0.5), (0.385, 0.53)):
        r = size * half * 0.34
        ring = []
        for qx, qy, start in ((1, 1, 0), (-1, 1, 90), (-1, -1, 180), (1, -1, 270)):
            for step in range(17):
                a = math.radians(start + step * 90 / 16)
                ring.append(bm.verts.new((qx * (size * half - r) + math.cos(a) * r, qy * (size * half - r) + math.sin(a) * r, z * size * 0.7)))
        rings.append(ring)
    for low, high in zip(rings, rings[1:]):
        for i in range(len(low)):
            bm.faces.new((low[i], low[(i + 1) % len(low)], high[(i + 1) % len(low)], high[i]))
    bm.faces.new(rings[-1])
    for face in bm.faces:
        face.smooth = True
    mesh = bpy.data.meshes.new('key')
    bm.to_mesh(mesh)
    obj = bpy.data.objects.new('key', mesh)
    scene.collection.objects.link(obj)
    obj.location = (x, y, base - drop)
    bevel = obj.modifiers.new('b', 'BEVEL')
    bevel.width = size * 0.022
    bevel.segments = 4
    bevel.limit_method = 'ANGLE'
    bevel.angle_limit = math.radians(28)
    obj.modifiers.new('wn', 'WEIGHTED_NORMAL')
    mesh.materials.append(satin('cream', args.get('cream', (0.82, 0.7, 0.5)), 0.42, metallic=0))
    ink = satin('ink', (0.008, 0.007, 0.006), 1.0, metallic=0)
    next(n for n in ink.node_tree.nodes if n.type == 'BSDF_PRINCIPLED').inputs['Specular IOR Level'].default_value = 0.0
    legend = word(OUTLINES['key'][0], 0.004, 0.0, ink, ink)
    place(legend, x=x, y=y)
    legend.location.z = base - drop + 0.53 * size * 0.7
    return obj


OUTLINES = json.load(open('C:/Users/owner/AppData/Local/Temp/ufyt-opus-work/blender/outlines.json'))
pair = OUTLINES[LANG + ('-wide' if WIDE else '-tall')]
key_size = 1.5
if WIDE:
    inner_left = -6.6 + pair[0]['width']
    inner_right = 6.6 - pair[1]['width']
    key = ((inner_left + inner_right) / 2, TOP - 2.2)
    well = 1.04
    spots = [dict(left=-6.6, y=key[1]), dict(right=6.6, y=key[1])]
else:
    key = (2.52, TOP - 3.45)
    well = 1.06
    spots = [dict(left=-3.42, y=TOP - 2.38), dict(left=-3.42, y=TOP - 4.52)]
print('KEY', LANG, key[0], TOP - key[1])

plate = prism([(-40, -30), (40, -30), (40, 30), (-40, 30)], -1.2, 0.0, 'plate')
plate.data.materials.append(turned(key))
plate.data.materials.append(satin('edge', (0.3, 0.3, 0.31), 0.22))
carve(plate, prism([(key[0] + math.cos(a) * well, key[1] + math.sin(a) * well) for a in [i * math.tau / 720 for i in range(720)]], -0.42, 1, 'well'))
if WIDE and args.get('bay', True):
    bx0, by0, bx1, by1 = args.get('bay_box', (-1.45, TOP - 8.68, 6.6, TOP - 4.04))
    carve(plate, prism(chamfered(bx0, by0, bx1, by1, 0.2), -0.3, 1, 'bay'))
for poly in plate.data.polygons:
    top = poly.normal.z > 0.9 and abs(poly.center.z) < 0.001
    poly.material_index = 0 if top else 1
bevel = plate.modifiers.new('b', 'BEVEL')
bevel.width = args.get('chamfer', 0.035)
bevel.segments = 1
bevel.limit_method = 'ANGLE'
bevel.angle_limit = math.radians(40)
bevel.use_clamp_overlap = False
bevel.material = 1

rest = machined('rest', args.get('rest', (0.42, 0.42, 0.45)), 0.42)
metal = machined('metal', args.get('metal', (0.86, 0.83, 0.78)), 0.44)
depth = args.get('depth', 0.42)
made = []
for index, item in enumerate(pair):
    finish = metal if (index == 0) == MUSIC else rest
    made.append(word(item, depth, 0.022, finish, finish))
for obj, spot in zip(made, spots):
    place(obj, **spot)

cap = keycap(key[0], key[1], key_size, -0.42)

parts = bpy.data.collections.new('parts')
ground = bpy.data.collections.new('ground')
idle = made[1 if MUSIC else 0]
sleeping = bpy.data.collections.new('sleeping')
sleeping.objects.link(idle)
for obj in scene.collection.objects:
    if obj.type == 'MESH' and obj != idle:
        (ground if obj == plate else parts).objects.link(obj)

side = -1 if MUSIC else 1
near, far = (AMBER, BLUE) if MUSIC else (BLUE, AMBER)
glow = WARM if MUSIC else ICE


def only(lamp, receivers):
    lamp.light_linking.receiver_collection = receivers
    return lamp


power = args.get('power', {})
kx, ky = key
reach = 1.0 if WIDE else 0.62
plate_at = args.get('plate_at', (12.0, 3.0, 5.0))
plate_to = args.get('plate_to', (3.5, 0.6))
only(area('plate', (side * plate_at[0] * reach, ky + plate_at[1], plate_at[2]), (side * plate_to[0] * reach, ky + plate_to[1], 0), 1.5, 3.0, power.get('plate', 900), near, args.get('spread', 70)), ground)
if WIDE:
    only(area('face', (side * 5.4, ky + 2.6, 9.0), (side * 3.0, ky, 0), 5.0, 3.5, power.get('face', 1550), glow), parts)
else:
    lit_y = bounds(made[0 if MUSIC else 1])
    lit_mid = (lit_y[2] + lit_y[3]) / 2
    only(area('face', (-5.2, lit_mid + 2.4, 8.0), (-1.0, lit_mid, 0), 4.0, 3.0, power.get('face', 1150), glow), parts)
only(area('edge', (side * 11.0 * reach, ky + 0.8, 1.3), (side * 2.0 * reach, ky, 0.2), 0.8, 4.0, power.get('edge', 300), near), parts)
only(area('idle', (-side * 3.0 * reach, ky + 6.5, 8.0), (-side * 3.6 * reach, ky, 0), 6, 2, power.get('idle', 190 if WIDE else 130), args.get('idle_color', (0.9, 0.93, 1.0))), sleeping)
area('counter', (-side * 11.5 * reach, ky + 1.5, 2.8), (-side * 5.0 * reach, ky, 0), 1.6, 4, power.get('counter', 320), far)
area('top', (0, ky + 5.5, 7.5), (0, ky, 0), 7, 1.6, power.get('top', 330), (1, 0.95, 0.88) if MUSIC else (0.86, 0.93, 1))
if power.get('foot'):
    only(area('foot', (2.6, ky - 11, 1.6), (2.6, ky - 2, 0), 8, 1.0, power['foot'], near), ground)

cam_data = bpy.data.cameras.new('cam')
cam_data.sensor_fit = 'HORIZONTAL'
cam_data.sensor_width = 36
cam_data.lens = args.get('lens', 40 if WIDE else 62)
cam = bpy.data.objects.new('cam', cam_data)
scene.collection.objects.link(cam)
cam.location = (0, 0, W * cam_data.lens / 36)
scene.camera = cam

if args.get('crop'):
    x0, y0, x1, y1 = args['crop'] if args['crop'] != 'key' else (key[0] - 1.2, key[1] - 1.2, key[0] + 1.2, key[1] + 1.2)
    scene.render.use_border = True
    scene.render.use_crop_to_border = True
    scene.render.border_min_x, scene.render.border_max_x = x0 / W + 0.5, x1 / W + 0.5
    scene.render.border_min_y, scene.render.border_max_y = y0 / H + 0.5, y1 / H + 0.5
scene.render.filepath = args['out']
bpy.ops.render.render(write_still=True)
print('DONE', args['out'])
