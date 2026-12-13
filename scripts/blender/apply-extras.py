# Turns codeto3d's material settings that Blender's glTF importer does not read
# into Principled BSDF settings. Run it after importing a codeto3d .glb.
#
# Blender 4.3's importer already reads these glTF extensions by itself:
#   KHR_materials_clearcoat    -> Coat Weight, Coat Roughness
#   KHR_materials_sheen        -> Sheen Weight 1, Sheen Tint = sheenColor, Sheen Roughness
#   KHR_materials_transmission -> Transmission Weight
#   KHR_materials_ior          -> IOR
#   KHR_materials_volume       -> a Volume Absorption node (when thickness > 0)
#   KHR_materials_specular     -> Specular IOR Level (= specular / 2), Specular Tint
# What it does not read, this script adds:
#   extras.codeto3d.subsurface (light under the surface; glTF has no extension for it)
#     -> Subsurface Weight = weight, Subsurface Radius = color (brightest channel 1),
#        Subsurface Scale = radius (meters)
#   thin see-through surfaces (transmission with no thickness: a thin sheet in glTF)
#     -> shadow rays pass straight through them. Cycles has no caustics, so a clear
#        shell (an eye's cornea, a window) otherwise throws a dark shadow.
#   strands (hair, fur, grass): glTF has no curves, so codeto3d writes them as
#     lines (a node `<name>_strands` marked extras.codeto3d.hair, `points` per
#     strand, the width of each point in the `_WIDTH` attribute). Blender's
#     importer reads those as a mesh of loose edges; this turns each into a
#     real hair object (Curves, the radius from `_WIDTH`) with a Principled
#     Hair BSDF (Chiang) made from the material's extras.codeto3d.hair: color
#     from root to tip along the strand, roughness, radial roughness, coat,
#     random color per strand. The color is set as melanin and melanin
#     redness (as real hair is colored), worked out so the hair looks like the
#     asked color (see `hair_params`); colors no hair has (green, blue) get a
#     tint on top.
#
# `world_bounds()` gives the box around what is drawn, in the world, as Blender
# shows it: posed by bones, with hair. Blender's own `bound_box` of a rigged mesh
# is the mesh before its bones move it, so framing a camera or standing a model
# on the floor by it goes wrong:
#   lo, hi = runpy.run_path("scripts/blender/apply-extras.py")["world_bounds"]()
#
# Use it from the command line, importing the file too:
#   blender --background --python scripts/blender/apply-extras.py -- model.glb [out.blend]
# or from another script, after bpy.ops.import_scene.gltf(...):
#   import runpy; runpy.run_path("scripts/blender/apply-extras.py")["apply"]()
import sys

import bpy
import numpy as np


def principled(mat):
    if not mat.use_nodes:
        return None
    for n in mat.node_tree.nodes:
        if n.type == "BSDF_PRINCIPLED":
            return n
    return None


def _thin_shadows(mat, bsdf):
    """Shadow rays pass through: Light Path 'Is Shadow Ray' mixes in a Transparent BSDF."""
    nt = mat.node_tree
    out = next((n for n in nt.nodes if n.type == "OUTPUT_MATERIAL"), None)
    if out is None or any(n.type == "BSDF_TRANSPARENT" for n in nt.nodes):
        return False
    surface = out.inputs["Surface"]
    if not surface.links or surface.links[0].from_node != bsdf:
        return False
    lp = nt.nodes.new("ShaderNodeLightPath")
    tr = nt.nodes.new("ShaderNodeBsdfTransparent")
    mix = nt.nodes.new("ShaderNodeMixShader")
    lp.location = (bsdf.location.x, bsdf.location.y + 300)
    tr.location = (bsdf.location.x + 150, bsdf.location.y + 150)
    mix.location = (out.location.x - 150, out.location.y)
    nt.links.new(lp.outputs["Is Shadow Ray"], mix.inputs["Fac"])
    nt.links.new(bsdf.outputs["BSDF"], mix.inputs[1])
    nt.links.new(tr.outputs["BSDF"], mix.inputs[2])
    nt.links.new(mix.outputs["Shader"], surface)
    return True


def _srgb_to_linear(c):
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


# How bright a mat of hair looks with the Principled Hair BSDF (Chiang, melanin
# mode), next to a white card in an even white sky, per color channel (linear):
# rows of melanin redness, columns of melanin, for roughness 0.3 (radial 0.3) and
# 0.7 (radial 0.8). Measured with scripts/blender/hair-swatches.py calibrate (Blender 4.3).
# Even the darkest hair keeps about 0.035 from its shine; `hair_params` matches
# the color to what is left after that shine.
HAIR_TABLE = {"melanin":[0.0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.78,0.85,0.9,0.94,0.97,0.99],"redness":[0.0,0.2,0.4,0.6,0.8,1.0],"roughness":[0.3,0.7],"albedo":[[[[0.37197,0.37197,0.37196],
  [0.21904,0.16801,0.10558],
  [0.14516,0.09979,0.05911],
  [0.1032,0.06957,0.04498],
  [0.07714,0.05338,0.03861],
  [0.06134,0.0445,0.03607],
  [0.0508,0.03953,0.03511],
  [0.04356,0.03683,0.03491],
  [0.03956,0.03564,0.03483],
  [0.03732,0.03529,0.035],
  [0.03619,0.03515,0.03503],
  [0.03552,0.03511,0.03508],
  [0.03539,0.03525,0.03524],
  [0.03529,0.03525,0.03525]],
  [[0.37684,0.37684,0.37684],
  [0.22728,0.17131,0.10277],
  [0.14951,0.10078,0.05777],
  [0.10753,0.07062,0.04424],
  [0.08206,0.05464,0.03845],
  [0.0642,0.04513,0.03606],
  [0.05306,0.04007,0.03532],
  [0.04541,0.03756,0.03551],
  [0.04064,0.03591,0.03501],
  [0.03751,0.035,0.03468],
  [0.03675,0.03544,0.03533],
  [0.03562,0.035,0.03496],
  [0.03539,0.03516,0.03515],
  [0.03529,0.03524,0.03524]],
  [[0.37134,0.37133,0.37133],
  [0.23551,0.1752,0.10085],
  [0.15832,0.104,0.0571],
  [0.11332,0.072,0.04332],
  [0.08553,0.05512,0.03796],
  [0.06819,0.04625,0.03657],
  [0.0558,0.04067,0.03544],
  [0.04682,0.03732,0.03499],
  [0.04188,0.03607,0.03507],
  [0.03865,0.03545,0.03508],
  [0.03691,0.03514,0.035],
  [0.03582,0.035,0.03495],
  [0.03485,0.0345,0.03449],
  [0.03555,0.03548,0.03547]],
  [[0.3669,0.36689,0.36689],
  [0.23903,0.17576,0.09804],
  [0.16586,0.10575,0.05568],
  [0.11961,0.07313,0.04251],
  [0.09215,0.05668,0.03791],
  [0.07269,0.04694,0.03612],
  [0.05885,0.04116,0.03554],
  [0.04884,0.03736,0.03475],
  [0.04343,0.03643,0.03534],
  [0.03985,0.03586,0.03544],
  [0.03741,0.03508,0.03492],
  [0.03665,0.03554,0.03548],
  [0.03553,0.03506,0.03505],
  [0.03546,0.03533,0.03533]],
  [[0.37335,0.37335,0.37334],
  [0.24521,0.17712,0.09464],
  [0.17327,0.10728,0.05397],
  [0.12781,0.07506,0.04197],
  [0.09748,0.05775,0.03787],
  [0.07662,0.04737,0.03601],
  [0.06252,0.04152,0.03529],
  [0.05156,0.03804,0.03525],
  [0.045,0.0362,0.03493],
  [0.04051,0.03521,0.03473],
  [0.03817,0.0352,0.03501],
  [0.03658,0.03504,0.03497],
  [0.03552,0.03482,0.0348],
  [0.03514,0.03497,0.03497]],
  [[0.37343,0.37343,0.37343],
  [0.25604,0.1822,0.09341],
  [0.18234,0.11032,0.05401],
  [0.13538,0.07643,0.04141],
  [0.10532,0.05891,0.03748],
  [0.0822,0.0481,0.0358],
  [0.06649,0.04188,0.03524],
  [0.05478,0.03831,0.03522],
  [0.04734,0.03622,0.03476],
  [0.04208,0.03536,0.0348],
  [0.03921,0.03519,0.03498],
  [0.03699,0.03485,0.03477],
  [0.03636,0.03537,0.03535],
  [0.03564,0.03539,0.03538]]],
  [[[0.61996,0.61996,0.61995],
  [0.41106,0.33413,0.22874],
  [0.29501,0.21714,0.131],
  [0.22302,0.15459,0.08703],
  [0.17368,0.11566,0.06284],
  [0.13634,0.08795,0.04809],
  [0.10801,0.06833,0.03959],
  [0.08522,0.05378,0.03487],
  [0.06932,0.04478,0.03279],
  [0.05596,0.03831,0.03171],
  [0.04806,0.03527,0.03165],
  [0.04103,0.03294,0.03133],
  [0.03623,0.03182,0.03127],
  [0.03327,0.0316,0.0315]],
  [[0.61996,0.61996,0.61996],
  [0.42022,0.33771,0.22331],
  [0.30742,0.22255,0.12861],
  [0.2326,0.15796,0.08475],
  [0.18276,0.11843,0.06109],
  [0.14468,0.09055,0.0471],
  [0.11551,0.07055,0.03886],
  [0.0902,0.05478,0.03423],
  [0.07351,0.04546,0.03242],
  [0.05948,0.03887,0.03158],
  [0.05045,0.03541,0.03142],
  [0.04331,0.03337,0.03153],
  [0.03773,0.03214,0.03149],
  [0.03333,0.03113,0.03101]],
  [[0.6163,0.61629,0.61628],
  [0.42991,0.34226,0.21918],
  [0.31735,0.22507,0.12427],
  [0.24502,0.16242,0.083],
  [0.19316,0.12179,0.05982],
  [0.15427,0.09346,0.04623],
  [0.12285,0.07244,0.03846],
  [0.09606,0.05614,0.0341],
  [0.07804,0.04637,0.0324],
  [0.06396,0.03983,0.0318],
  [0.05342,0.03583,0.03149],
  [0.04554,0.03346,0.03139],
  [0.03895,0.03197,0.03124],
  [0.03446,0.03151,0.03136]],
  [[0.6188,0.6188,0.61879],
  [0.4418,0.34798,0.21606],
  [0.32887,0.22858,0.12105],
  [0.25564,0.16477,0.08004],
  [0.2026,0.12382,0.05781],
  [0.16296,0.09534,0.04507],
  [0.13013,0.07362,0.03739],
  [0.10379,0.05781,0.03376],
  [0.08389,0.04743,0.03225],
  [0.06825,0.0404,0.03173],
  [0.05732,0.03634,0.03152],
  [0.04786,0.03341,0.03112],
  [0.04145,0.0326,0.03174],
  [0.03537,0.03145,0.03127]],
  [[0.6197,0.6197,0.6197],
  [0.45015,0.35057,0.21028],
  [0.34089,0.2321,0.11772],
  [0.26959,0.16937,0.0784],
  [0.21471,0.12683,0.05616],
  [0.17294,0.09757,0.04384],
  [0.14008,0.07608,0.03713],
  [0.11134,0.05909,0.03336],
  [0.09092,0.04862,0.03212],
  [0.07336,0.0409,0.03151],
  [0.06107,0.03647,0.03121],
  [0.05166,0.03394,0.03136],
  [0.0435,0.03241,0.03143],
  [0.0368,0.03163,0.03142]],
  [[0.61645,0.61644,0.61643],
  [0.46652,0.35895,0.20846],
  [0.35752,0.23822,0.11563],
  [0.2828,0.17197,0.07595],
  [0.22852,0.1303,0.05516],
  [0.18441,0.09968,0.04289],
  [0.14916,0.07724,0.03628],
  [0.12044,0.06048,0.03295],
  [0.09861,0.04966,0.03184],
  [0.08046,0.04204,0.03168],
  [0.0667,0.03731,0.03154],
  [0.05632,0.03436,0.0314],
  [0.0467,0.03264,0.03151],
  [0.03882,0.03172,0.03146]]]]}


def _lerp(a, b, t):
    return a + (b - a) * t


def _table_color(mi, ri, t):
    """The table's color, less the darkest hair's shine, at fractional melanin index `mi`, redness index `ri`,
    roughness blend `t` (0: the first roughness, 1: the second)."""
    tab = HAIR_TABLE["albedo"]
    nm, nr = len(HAIR_TABLE["melanin"]), len(HAIR_TABLE["redness"])
    i0, j0 = min(int(mi), nm - 2), min(int(ri), nr - 2)
    fi, fj = mi - i0, ri - j0
    out = []
    for c in range(3):
        v = []
        for k in (0, 1):
            # Less the shine (what the darkest hair keeps): the color asked
            # for is the hair's own color, the shine comes on top of it.
            fa, fb = tab[k][j0][-1][c], tab[k][j0 + 1][-1][c]
            a = _lerp(tab[k][j0][i0][c], tab[k][j0][i0 + 1][c], fi) - fa
            b = _lerp(tab[k][j0 + 1][i0][c], tab[k][j0 + 1][i0 + 1][c], fi) - fb
            v.append(max(0.0, _lerp(a, b, fj)))
        out.append(_lerp(v[0], v[1], t))
    return out


def hair_params(color, roughness=0.5):
    """Melanin, melanin redness and a tint for the Principled Hair BSDF so that
    hair looks like `color` (linear RGB, as a flat card of that color would look
    in the same light). Searches the measured HAIR_TABLE; what melanin cannot
    give (a hue no hair has) goes into the tint. Returns (melanin, redness, tint)."""
    import math
    r0, r1 = HAIR_TABLE["roughness"]
    t = min(1.0, max(0.0, (roughness - r0) / (r1 - r0)))
    nm, nr = len(HAIR_TABLE["melanin"]), len(HAIR_TABLE["redness"])
    eps = 0.004
    want = [math.log(max(c, 0.0) + eps) for c in color]
    best = None
    steps_m, steps_r = 8, 4
    for a in range((nm - 1) * steps_m + 1):
        mi = a / steps_m
        for b in range((nr - 1) * steps_r + 1):
            ri = b / steps_r
            got = _table_color(mi, ri, t)
            g = [math.log(c + eps) for c in got]
            # brightness counts most, then the hue
            lum = (sum(want) - sum(g)) / 3
            err = 3 * lum * lum + sum((w - x - lum) ** 2 for w, x in zip(want, g))
            if best is None or err < best[0]:
                best = (err, mi, ri, got)
    _, mi, ri, got = best
    mel_axis, red_axis = HAIR_TABLE["melanin"], HAIR_TABLE["redness"]
    i0, j0 = min(int(mi), nm - 2), min(int(ri), nr - 2)
    melanin = _lerp(mel_axis[i0], mel_axis[i0 + 1], mi - i0)
    redness = _lerp(red_axis[j0], red_axis[j0 + 1], ri - j0)
    # A hue melanin cannot make: tint toward it (1 = no change).
    ratio = [(max(c, 0.0) + eps) / (g + eps) for c, g in zip(color, got)]
    top = max(ratio)
    tint = [r / top for r in ratio]
    if min(tint) > 0.8:
        tint = [1.0, 1.0, 1.0]
    return melanin, redness, tint


def _hair_material(src, look, mode="MELANIN"):
    """A Principled Hair BSDF (Chiang) from a glTF material's base color and its
    extras.codeto3d.hair (colors in linear RGB). `mode` "MELANIN" (default): the
    color as melanin, redness and tint (see `hair_params`), so it looks like the
    asked color; "COLOR": Blender's direct coloring (looks much lighter than asked)."""
    name = (src.name if src else "strands") + "_hair"
    mat = bpy.data.materials.get(name)
    if mat is not None:
        return mat
    base = None
    b = principled(src) if src is not None else None
    if b is not None:
        base = tuple(b.inputs["Base Color"].default_value)[:3]
    look = dict(look) if look is not None else {}
    color = tuple(look.get("color", base or (0.2, 0.1, 0.05)))
    root = tuple(look.get("rootColor", color))
    tip = tuple(look.get("tipColor", color))
    rough = float(look.get("roughness", b.inputs["Roughness"].default_value if b is not None else 0.35))
    radial = float(look.get("radialRoughness", 0.3))
    variation = float(look.get("variation", 0.15))
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    nt = mat.node_tree
    nt.nodes.clear()
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    hair = nt.nodes.new("ShaderNodeBsdfHairPrincipled")
    hair.model = "CHIANG"
    hair.inputs["Roughness"].default_value = rough
    hair.inputs["Radial Roughness"].default_value = radial
    hair.inputs["Coat"].default_value = float(look.get("coat", 0.0))
    hair.inputs["IOR"].default_value = float(look.get("ior", 1.55))
    hair.inputs["Random Roughness"].default_value = 0.1
    info = nt.nodes.new("ShaderNodeHairInfo")
    info.location, hair.location, out.location = (-800, 0), (-60, 0), (240, 0)
    nt.links.new(hair.outputs["BSDF"], out.inputs["Surface"])

    def ramp(values, at):
        """A color ramp along the strand (root, the color at 45%, tip)."""
        r = nt.nodes.new("ShaderNodeValToRGB")
        r.location = at
        els = r.color_ramp.elements
        els[0].position, els[0].color = 0.0, (*values[0], 1.0)
        els[1].position, els[1].color = 1.0, (*values[2], 1.0)
        mid = els.new(0.45)
        mid.color = (*values[1], 1.0)
        nt.links.new(info.outputs["Intercept"], r.inputs["Fac"])
        return r

    if mode == "MELANIN":
        hair.parametrization = "MELANIN"
        params = [hair_params(c, rough) for c in (root, color, tip)]
        # Melanin and redness ride along the strand in a ramp's red and green.
        mel = ramp([(m, r, 0.0) for m, r, _ in params], (-560, 120))
        sep = nt.nodes.new("ShaderNodeSeparateColor")
        sep.location = (-300, 120)
        nt.links.new(mel.outputs["Color"], sep.inputs["Color"])
        nt.links.new(sep.outputs["Red"], hair.inputs["Melanin"])
        nt.links.new(sep.outputs["Green"], hair.inputs["Melanin Redness"])
        tints = [tuple(t) for _, _, t in params]
        if any(t != (1.0, 1.0, 1.0) for t in tints):
            tr = ramp(tints, (-560, -200))
            nt.links.new(tr.outputs["Color"], hair.inputs["Tint"])
        else:
            hair.inputs["Tint"].default_value = (1.0, 1.0, 1.0, 1.0)
        # Each strand a little lighter or darker than the next.
        hair.inputs["Random Color"].default_value = min(1.0, variation)
        return mat

    hair.parametrization = "COLOR"
    # Color along the strand: root color, the color, then the tip color.
    r = ramp([root, color, tip], (-560, 120))
    # Each strand a little lighter or darker than the next: color * (1 + variation * 1.4 * (random - 0.5)).
    vary = nt.nodes.new("ShaderNodeMath")
    vary.operation = "MULTIPLY_ADD"
    nt.links.new(info.outputs["Random"], vary.inputs[0])
    v = variation * 1.4
    vary.inputs[1].default_value = v
    vary.inputs[2].default_value = 1.0 - v * 0.5
    scale = nt.nodes.new("ShaderNodeVectorMath")
    scale.operation = "SCALE"
    nt.links.new(r.outputs["Color"], scale.inputs[0])
    nt.links.new(vary.outputs["Value"], scale.inputs["Scale"])
    nt.links.new(scale.outputs["Vector"], hair.inputs["Color"])
    vary.location, scale.location = (-560, -160), (-300, 0)
    return mat


def make_hair(verbose=True):
    """Turns codeto3d's strands (line meshes marked extras.codeto3d.hair) into
    Blender hair (Curves objects with Principled Hair). Returns the changes."""
    changes = []
    for ob in list(bpy.data.objects):
        extras = ob.get("codeto3d")
        hair = extras.get("hair") if extras is not None else None
        if hair is None or ob.type != "MESH":
            continue
        me = ob.data
        per = int(hair.get("points", 2))
        nv = len(me.vertices)
        if per < 2 or nv % per != 0:
            changes.append(f"{ob.name}: strands skipped ({nv} points do not make strands of {per})")
            continue
        n = nv // per
        co = np.empty(nv * 3, dtype=np.float32)
        me.vertices.foreach_get("co", co)
        width = np.full(nv, 0.0001, dtype=np.float32)
        wa = me.attributes.get("_WIDTH")
        if wa is not None and len(wa.data) == nv:
            wa.data.foreach_get("value", width)
        curves = bpy.data.hair_curves.new(ob.name)
        curves.add_curves([per] * n)
        curves.attributes["position"].data.foreach_set("vector", co)
        radius = curves.attributes.get("radius") or curves.attributes.new("radius", "FLOAT", "POINT")
        radius.data.foreach_set("value", width * 0.5)
        src = me.materials[0] if len(me.materials) else None
        look = None
        if src is not None and src.get("codeto3d") is not None:
            look = src["codeto3d"].get("hair")
        mat = _hair_material(src, look)
        curves.materials.append(mat)
        new = bpy.data.objects.new(ob.name, curves)
        for col in ob.users_collection:
            col.objects.link(new)
        new.parent = ob.parent
        new.matrix_parent_inverse = ob.matrix_parent_inverse.copy()
        new.matrix_basis = ob.matrix_basis.copy()
        new["codeto3d"] = {"hair": dict(hair)}
        name = ob.name
        bpy.data.objects.remove(ob, do_unlink=True)
        bpy.data.meshes.remove(me)
        new.name = name
        changes.append(f"{name}: {n} strands of {per} points -> hair curves, material {mat.name}")
    if verbose:
        for c in changes:
            print("  " + c)
    return changes


def world_bounds(objects=None, depsgraph=None):
    """The box (lo, hi: two (x, y, z) tuples) around `objects` (default every mesh
    and hair object in the scene) in the world, as Blender draws them: meshes
    after their modifiers (posed by bones), hair curves at their points. None
    when there is nothing. Use it instead of `bound_box`, which for a rigged mesh
    is the mesh before its bones place it."""
    dg = depsgraph or bpy.context.evaluated_depsgraph_get()
    obs = objects if objects is not None else [o for o in bpy.context.scene.objects if o.type in ("MESH", "CURVES")]
    lo, hi = [float("inf")] * 3, [float("-inf")] * 3
    for ob in obs:
        ev = ob.evaluated_get(dg)
        m = np.array(ev.matrix_world, dtype=np.float64)
        if ob.type == "MESH":
            me = ev.to_mesh()
            n = len(me.vertices)
            co = np.empty(n * 3, dtype=np.float64)
            me.vertices.foreach_get("co", co)
            ev.to_mesh_clear()
        elif ob.type == "CURVES":
            pos = ev.data.attributes["position"]
            n = len(pos.data)
            co = np.empty(n * 3, dtype=np.float64)
            pos.data.foreach_get("vector", co)
        else:
            continue
        if n == 0:
            continue
        p = co.reshape(-1, 3) @ m[:3, :3].T + m[:3, 3]
        lo = [min(a, b) for a, b in zip(lo, p.min(axis=0))]
        hi = [max(a, b) for a, b in zip(hi, p.max(axis=0))]
    if lo[0] == float("inf"):
        return None
    return tuple(lo), tuple(hi)


def apply(materials=None, thin_shadows=True, verbose=True, hair=True):
    """Applies codeto3d's extras to `materials` (default: every material in the file).
    Returns a list of the changes made, one line each."""
    changes = []
    for mat in materials if materials is not None else bpy.data.materials:
        b = principled(mat)
        if b is None:
            continue
        extras = mat.get("codeto3d")
        sub = extras.get("subsurface") if extras is not None else None
        if sub is not None:
            weight = float(sub.get("weight", 0.0))
            color = [float(c) for c in sub.get("color", (1.0, 0.2, 0.1))]
            top = max(max(color), 1e-6)
            radius = tuple(c / top for c in color)
            scale = float(sub.get("radius", 0.005))
            b.inputs["Subsurface Weight"].default_value = weight
            b.inputs["Subsurface Radius"].default_value = radius
            b.inputs["Subsurface Scale"].default_value = scale
            changes.append(f"{mat.name}: Subsurface Weight {weight:.3g}, Radius {tuple(round(r, 3) for r in radius)}, Scale {scale:.3g} m")
        out = next((n for n in mat.node_tree.nodes if n.type == "OUTPUT_MATERIAL"), None)
        has_volume = out is not None and out.inputs["Volume"].is_linked
        transmission = b.inputs["Transmission Weight"]
        if thin_shadows and not transmission.is_linked and transmission.default_value > 0 and not has_volume:
            if _thin_shadows(mat, b):
                changes.append(f"{mat.name}: thin see-through sheet, shadow rays pass through")
            try:
                mat.surface_render_method = "DITHERED"  # EEVEE: see-through drawn with the scene's depth
            except AttributeError:
                pass
    if hair:
        changes += make_hair(verbose=False)
    if verbose:
        print("codeto3d apply-extras:" if changes else "codeto3d apply-extras: nothing to change")
        for c in changes:
            print("  " + c)
    return changes


if __name__ == "__main__":
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    if argv:
        bpy.ops.wm.read_factory_settings(use_empty=True)
        bpy.ops.import_scene.gltf(filepath=argv[0])
    apply()
    box = world_bounds()
    if box is not None:
        print("codeto3d apply-extras: world bounds (posed, with hair) %s to %s" % tuple(tuple(round(v, 4) for v in c) for c in box))
    if len(argv) > 1:
        bpy.ops.wm.save_as_mainfile(filepath=argv[1])
