# Hair color in Blender: measure, and check, how strands with the Principled Hair BSDF
# (Chiang, melanin parametrization) look next to flat cards of the asked color.
#
#   blender --background --factory-startup --python scripts/blender/hair-swatches.py -- calibrate out.json
#       Renders a grid of hair patches (melanin x redness, for two roughnesses) under an even
#       white sky and writes how bright each looks next to a white card (its "albedo": the
#       table HAIR_TABLE in apply-extras.py comes from this).
#   blender --background --factory-startup --python scripts/blender/hair-swatches.py -- check out.png [samples]
#       Renders hair patches made by apply-extras.py for a few hair colors (black, browns,
#       auburn, blond), each beside a flat card of the asked color, in a studio light,
#       with the old direct-color mode in a second row. Prints the measured colors.
import json
import math
import os
import runpy
import sys

import bpy
import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
MODE = argv[0] if argv else "check"
OUT = argv[1] if len(argv) > 1 else os.path.join(HERE, f"hair-{MODE}.png")
SAMPLES = int(argv[2]) if len(argv) > 2 else 96

extras = runpy.run_path(os.path.join(HERE, "apply-extras.py"))

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.engine = "CYCLES"
scene.cycles.device = "CPU"
scene.cycles.samples = SAMPLES
scene.cycles.use_denoising = False
scene.cycles.max_bounces = 16
scene.cycles.transparent_max_bounces = 32
scene.cycles_curves.shape = "THICK"
scene.view_settings.view_transform = "Standard"
scene.render.film_transparent = True

PATCH = 1.0       # each patch is 1 x 1
GAP = 0.25
RADIUS = 0.006    # strand radius
LAYERS = 8        # strands lie in this many layers: a thick mat, no gaps


def patch(name, x, y, mat):
    """A square mat of straight strands lying along X, at (x, y)."""
    rng = np.random.default_rng(abs(hash(name)) % (2 ** 32))
    rows = int(PATCH / (RADIUS * 1.6))
    n = rows * LAYERS
    per = 6
    curves = bpy.data.hair_curves.new(name)
    curves.add_curves([per] * n)
    pos = np.zeros((n, per, 3), dtype=np.float32)
    k = 0
    for layer in range(LAYERS):
        for r in range(rows):
            yy = y - PATCH / 2 + (r + 0.5) * PATCH / rows + rng.uniform(-0.3, 0.3) * RADIUS
            z = -layer * RADIUS * 1.2 + rng.uniform(-0.3, 0.3) * RADIUS
            wob = rng.uniform(-1, 1, size=per) * RADIUS * 0.6
            for i in range(per):
                pos[k, i] = (x - PATCH / 2 + PATCH * i / (per - 1), yy + wob[i], z)
            k += 1
    curves.attributes["position"].data.foreach_set("vector", pos.reshape(-1))
    radius = curves.attributes.get("radius") or curves.attributes.new("radius", "FLOAT", "POINT")
    radius.data.foreach_set("value", np.full(n * per, RADIUS, dtype=np.float32))
    curves.materials.append(mat)
    ob = bpy.data.objects.new(name, curves)
    scene.collection.objects.link(ob)
    return ob


def card(name, x, y, color, size=PATCH):
    bpy.ops.mesh.primitive_plane_add(size=size, location=(x, y, 0))
    ob = bpy.context.active_object
    ob.name = name
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = extras["principled"](m)
    b.inputs["Base Color"].default_value = (*color, 1.0)
    b.inputs["Roughness"].default_value = 1.0
    b.inputs["Specular IOR Level"].default_value = 0.0
    ob.data.materials.append(m)
    return ob


def melanin_material(name, melanin, redness, rough, radial):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    nt = m.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    h = nt.nodes.new("ShaderNodeBsdfHairPrincipled")
    h.model = "CHIANG"
    h.parametrization = "MELANIN"
    h.inputs["Melanin"].default_value = melanin
    h.inputs["Melanin Redness"].default_value = redness
    h.inputs["Roughness"].default_value = rough
    h.inputs["Radial Roughness"].default_value = radial
    h.inputs["Random Color"].default_value = 0.0
    h.inputs["Random Roughness"].default_value = 0.0
    nt.links.new(h.outputs["BSDF"], out.inputs["Surface"])
    return m


def camera(cx, cy, w, h, res_x):
    cam = bpy.data.cameras.new("cam")
    cam.type = "ORTHO"
    cam.ortho_scale = max(w, h)
    ob = bpy.data.objects.new("cam", cam)
    ob.location = (cx, cy, 10)
    scene.collection.objects.link(ob)
    scene.camera = ob
    scene.render.resolution_x = res_x
    scene.render.resolution_y = max(8, int(res_x * h / w))


def render_exr(path):
    scene.render.image_settings.file_format = "OPEN_EXR"
    scene.render.image_settings.color_depth = "32"
    scene.render.filepath = path
    bpy.ops.render.render(write_still=True)
    img = bpy.data.images.load(path)
    w, h = img.size
    px = np.array(img.pixels[:], dtype=np.float32).reshape(h, w, 4)
    return px


def mean_in(px, x, y, cx, cy, w, h, size=PATCH * 0.7):
    """The mean color of opaque pixels in a square of `size` around world (x, y)."""
    H, W, _ = px.shape
    sx, sy = W / w, H / h
    x0, x1 = int((x - size / 2 - (cx - w / 2)) * sx), int((x + size / 2 - (cx - w / 2)) * sx)
    y0, y1 = int((y - size / 2 - (cy - h / 2)) * sy), int((y + size / 2 - (cy - h / 2)) * sy)
    region = px[y0:y1, x0:x1]
    mask = region[..., 3] > 0.98
    return region[..., :3][mask].mean(axis=0) if mask.any() else np.zeros(3)


def even_sky():
    world = bpy.data.worlds.new("sky")
    scene.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (1, 1, 1, 1)
    world.node_tree.nodes["Background"].inputs["Strength"].default_value = 1.0


def studio():
    world = bpy.data.worlds.new("studio")
    scene.world = world
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.5, 0.55, 0.62, 1)
    world.node_tree.nodes["Background"].inputs["Strength"].default_value = 0.35
    for name, loc, e, s in [("key", (3, -4, 6), 900, 3), ("fill", (-5, -2, 3), 250, 5), ("rim", (0, 6, 4), 500, 2)]:
        d = bpy.data.lights.new(name, "AREA")
        d.energy, d.size = e, s
        ob = bpy.data.objects.new(name, d)
        ob.location = loc
        c = ob.constraints.new("TRACK_TO")
        tgt = bpy.data.objects.get("target") or bpy.data.objects.new("target", None)
        if tgt.name not in scene.collection.objects:
            scene.collection.objects.link(tgt)
        c.target = tgt
        c.track_axis = "TRACK_NEGATIVE_Z"
        c.up_axis = "UP_Y"
        scene.collection.objects.link(ob)


if MODE == "calibrate":
    even_sky()
    MEL = [0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.78, 0.85, 0.9, 0.94, 0.97, 0.99]
    RED = [0.0, 0.2, 0.4, 0.6, 0.8, 1.0]
    ROUGH = [(0.3, 0.3), (0.7, 0.8)]
    step = PATCH + GAP
    spots = []
    for ri, (rough, radial) in enumerate(ROUGH):
        for j, red in enumerate(RED):
            for i, mel in enumerate(MEL):
                x, y = i * step, -(ri * (len(RED) + 1) + j) * step
                patch(f"h_{ri}_{j}_{i}", x, y, melanin_material(f"m_{ri}_{j}_{i}", mel, red, rough, radial))
                spots.append((ri, j, i, x, y))
    # white reference cards in the spare row
    wy = -len(RED) * step
    card("white", 0.0, wy, (1.0, 1.0, 1.0))
    w = len(MEL) * step
    h = (len(ROUGH) * (len(RED) + 1)) * step
    cx, cy = (len(MEL) - 1) * step / 2, -(h - step) / 2
    camera(cx, cy, w, h, 1400)
    px = render_exr(os.path.splitext(OUT)[0] + ".exr")
    white = mean_in(px, 0.0, wy, cx, cy, w, h)
    table = {"melanin": MEL, "redness": RED, "roughness": [r for r, _ in ROUGH], "radialRoughness": [r for _, r in ROUGH], "white": white.tolist(), "albedo": {}}
    for ri, j, i, x, y in spots:
        c = mean_in(px, x, y, cx, cy, w, h) / np.maximum(white, 1e-6)
        table["albedo"].setdefault(str(ri), [[None] * len(MEL) for _ in RED])[j][i] = [round(float(v), 5) for v in c]
    with open(OUT, "w") as f:
        json.dump(table, f, indent=1)
    print("wrote", OUT, "white", white)
else:
    studio()
    srgb = lambda h: [extras["_srgb_to_linear"](int(h[i:i + 2], 16) / 255) for i in (1, 3, 5)]
    COLORS = [("black", "#0d0b0a"), ("very dark brown", "#0f0603"), ("dark brown", "#1d0d06"), ("brown", "#4a2c18"),
              ("auburn", "#7a2e14"), ("light brown", "#8a6440"), ("blond", "#c9a26b")]
    step = PATCH * 2 + GAP * 2
    rows = []
    for i, (name, hexc) in enumerate(COLORS):
        lin = srgb(hexc)
        x = i * step
        for row, mode in enumerate(["MELANIN", "COLOR"]):
            look = {"color": lin, "rootColor": lin, "tipColor": lin, "roughness": 0.5, "radialRoughness": 0.5, "variation": 0.0, "coat": 0.0}
            src = bpy.data.materials.new(f"src_{i}_{row}")
            mat = extras["_hair_material"](src, look, mode=mode)
            y = -row * (PATCH + GAP)
            patch(f"hair_{i}_{row}", x, y, mat)
            rows.append((name, hexc, mode, x, y))
        card(f"card_{i}", x + PATCH + GAP * 0.5, 0.0, lin)
        card(f"card2_{i}", x + PATCH + GAP * 0.5, -(PATCH + GAP), lin)
    w = len(COLORS) * step
    h = 2 * (PATCH + GAP)
    cx, cy = (len(COLORS) - 1) * step / 2 + (PATCH + GAP * 0.5) / 2, -(PATCH + GAP) / 2
    bpy.data.objects["target"].location = (cx, cy, 0)
    camera(cx, cy, w, h, 2100)
    px = render_exr(os.path.splitext(OUT)[0] + ".exr")
    print("hair color check (linear; hair mean vs the card beside it, same light):")
    for name, hexc, mode, x, y in rows:
        hm = mean_in(px, x, y, cx, cy, w, h)
        cm = mean_in(px, x + PATCH + GAP * 0.5, y, cx, cy, w, h)
        print(f"  {name:16s} {hexc} {mode:8s} hair {np.round(hm, 4)}  card {np.round(cm, 4)}  ratio {np.round(hm / np.maximum(cm, 1e-6), 2)}")
    scene.render.image_settings.file_format = "PNG"
    scene.render.image_settings.color_depth = "8"
    scene.render.film_transparent = False
    scene.view_settings.view_transform = "AgX"
    scene.render.filepath = OUT
    bpy.ops.render.render(write_still=True)
    print("wrote", OUT)
