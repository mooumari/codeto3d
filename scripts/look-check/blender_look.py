# Renders a .glb in Blender with studio room light (used by look.mjs):
# blender -b -P blender_look.py -- <in.glb> <report.json> <CYCLES|EEVEE> <size> <out.png> <yaw> <pitch> <fov> [<out.png> <yaw> <pitch> <fov> ...]
# Loads the file once and draws every view listed.
import bpy, sys, json, math, mathutils

argv = sys.argv[sys.argv.index("--") + 1:]
src, rep, engine, size = argv[0], argv[1], argv[2], float(argv[3])
views = [(argv[i], float(argv[i + 1]), float(argv[i + 2]), float(argv[i + 3])) for i in range(4, len(argv) - 3, 4)]

bpy.ops.wm.read_factory_settings(use_empty=True)
msgs = []
try:
    bpy.ops.import_scene.gltf(filepath=src)
except Exception as e:
    msgs.append("IMPORT ERROR: " + str(e))

report = {"objects": 0, "meshes": 0, "armatures": 0, "materials": {}, "messages": msgs}
for o in bpy.data.objects:
    report["objects"] += 1
    if o.type == "MESH":
        report["meshes"] += 1
    if o.type == "ARMATURE":
        report["armatures"] += 1

for m in bpy.data.materials:
    info = {}
    if m.use_nodes:
        bsdf = next((n for n in m.node_tree.nodes if n.type == "BSDF_PRINCIPLED"), None)
        if bsdf:
            def val(name):
                s = bsdf.inputs[name]
                if s.is_linked:
                    return "linked:" + s.links[0].from_node.type
                v = s.default_value
                try:
                    return [round(x, 3) for x in v]
                except TypeError:
                    return round(v, 3)
            for k in ["Base Color", "Metallic", "Roughness", "Alpha", "Emission Color", "Emission Strength"]:
                info[k] = val(k)
    info["blend"] = getattr(m, "surface_render_method", "?")
    report["materials"][m.name] = info

# Frame all meshes with a 3/4 view camera.
helpers = [o for o in bpy.data.objects if any(c.name == "glTF_not_exported" for c in o.users_collection)]
for o in helpers:
    o.hide_render = True
meshes = [o for o in bpy.data.objects if o.type == "MESH" and o not in helpers]
pts = []
dg = bpy.context.evaluated_depsgraph_get()
for o in meshes:
    for c in o.bound_box:
        pts.append(o.matrix_world @ mathutils.Vector(c))
lo = mathutils.Vector((min(p.x for p in pts), min(p.y for p in pts), min(p.z for p in pts)))
hi = mathutils.Vector((max(p.x for p in pts), max(p.y for p in pts), max(p.z for p in pts)))
center = (lo + hi) / 2
radius = (hi - lo).length / 2
report["size"] = [round(v, 4) for v in (hi - lo)]

scene = bpy.context.scene
cam_data = bpy.data.cameras.new("cam")
cam = bpy.data.objects.new("cam", cam_data)
scene.collection.objects.link(cam)
scene.camera = cam


def aim(yaw, pitch, fov_deg):
    fov = math.radians(fov_deg)
    cam_data.lens = 18 / math.tan(fov / 2)  # 36mm sensor
    # glTF +Z front, +Y up -> Blender: front is -Y, up is +Z. Yaw turns toward the
    # model's left (+X), pitch looks down from above, as in codeto3d's views.
    y, p = math.radians(yaw), math.radians(pitch)
    d = mathutils.Vector((math.sin(y) * math.cos(p), -math.cos(y) * math.cos(p), math.sin(p))).normalized()
    dist = radius / math.sin(fov / 2) * 1.06
    cam.location = center + d * dist
    cam.rotation_euler = (-d).to_track_quat("-Z", "Y").to_euler()
    cam_data.clip_start = dist * 0.01
    cam_data.clip_end = dist * 10

world = bpy.data.worlds.new("w")
scene.world = world
world.use_nodes = True
nt = world.node_tree
env = nt.nodes.new("ShaderNodeTexEnvironment")
env.image = bpy.data.images.load(bpy.utils.system_resource("DATAFILES") + "/studiolights/world/interior.exr")
# The room picture is warm (it turns grey metal gold): take its light, not its color.
gray = nt.nodes.new("ShaderNodeHueSaturation")
gray.inputs["Saturation"].default_value = 0.0
nt.links.new(env.outputs["Color"], gray.inputs["Color"])
bg = nt.nodes["Background"]
nt.links.new(gray.outputs["Color"], bg.inputs["Color"])
# Dimmer than the picture as stored: closer to three.js's room, so the two agree.
bg.inputs["Strength"].default_value = 0.6

# A floor that only catches shadows, so the object sits somewhere.
bpy.ops.mesh.primitive_plane_add(size=radius * 20, location=(center.x, center.y, lo.z))
floor = bpy.context.active_object
floor.is_shadow_catcher = True

scene.render.engine = "CYCLES" if engine == "CYCLES" else "BLENDER_EEVEE_NEXT"
if engine == "CYCLES":
    scene.cycles.samples = 64
    scene.cycles.use_denoising = True
    scene.cycles.device = "CPU"
scene.render.film_transparent = True
scene.render.resolution_x = scene.render.resolution_y = int(size)
scene.view_settings.view_transform = "Khronos PBR Neutral"
# Put the picture on the same light gray as the other previews (the shadow
# catcher's shadow stays).
scene.use_nodes = True
ct = scene.node_tree
layers = next(n for n in ct.nodes if n.type == "R_LAYERS")
comp = next(n for n in ct.nodes if n.type == "COMPOSITE")
over = ct.nodes.new("CompositorNodeAlphaOver")
# #e8eaec in linear light (the view transform is applied after).
over.inputs[1].default_value = (0.807, 0.823, 0.838, 1.0)
ct.links.new(layers.outputs["Image"], over.inputs[2])
ct.links.new(over.outputs["Image"], comp.inputs["Image"])
scene.render.image_settings.color_mode = "RGB"
for out, yaw, pitch, fov_deg in views:
    aim(yaw, pitch, fov_deg)
    scene.render.filepath = out
    bpy.ops.render.render(write_still=True)

with open(rep, "w") as f:
    json.dump(report, f, indent=1)
