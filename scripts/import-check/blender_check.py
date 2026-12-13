# Run by blender.mjs inside Blender:
#   blender --background --factory-startup --python blender_check.py -- <dir>
# <dir> holds rigged.glb, one <pose>.glb per pose (codeto3d's frozen export) and
# poses.json: pose -> bone -> 4x4 deformation matrix (glTF world space, column-major).
# For each pose: import the rigged file, move every bone by its matrix, and compare
# Blender's deformed meshes with the frozen export, as point sets.
import json
import os
import sys

import bpy
from mathutils import Matrix
from mathutils.kdtree import KDTree

TOLERANCE = 1e-4  # meters

d = sys.argv[sys.argv.index("--") + 1]
poses = json.load(open(os.path.join(d, "poses.json")))

# glTF is Y up, Blender is Z up: (x, y, z) -> (x, -z, y).
C = Matrix(((1, 0, 0, 0), (0, 0, -1, 0), (0, 1, 0, 0), (0, 0, 0, 1)))


def clear():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def world_points():
    deps = bpy.context.evaluated_depsgraph_get()
    pts = []
    for ob in bpy.context.scene.objects:
        # Skip hidden helpers, like the importer's bone-display Icosphere.
        if ob.type != "MESH" or not ob.visible_get():
            continue
        ev = ob.evaluated_get(deps)
        me = ev.to_mesh()
        pts += [ev.matrix_world @ v.co for v in me.vertices]
        ev.to_mesh_clear()
    return pts


def gap(a, b):
    """Largest distance from a point of `a` to the nearest point of `b`."""
    tree = KDTree(len(b))
    for i, p in enumerate(b):
        tree.insert(p, i)
    tree.balance()
    return max(tree.find(p)[2] for p in a)


def matrix(cols):
    m = Matrix([cols[r::4] for r in range(4)])  # column-major -> rows
    return C @ m @ C.inverted()


failed = False
for pose, bones in poses.items():
    clear()
    bpy.ops.import_scene.gltf(filepath=os.path.join(d, "rigged.glb"))
    arms = [o for o in bpy.context.scene.objects if o.type == "ARMATURE"]
    for arm in arms:
        A = arm.matrix_world
        pbones = arm.pose.bones
        # Parents first: a pose bone's matrix depends on its parent's.
        order = sorted(pbones, key=lambda pb: len(pb.parent_recursive))
        for pb in order:
            if pb.name not in bones:
                continue
            S = A.inverted() @ matrix(bones[pb.name]) @ A
            pb.matrix = S @ pb.bone.matrix_local
            bpy.context.view_layer.update()
    got = world_points()
    bone_count = sum(len(a.pose.bones) for a in arms)

    clear()
    bpy.ops.import_scene.gltf(filepath=os.path.join(d, pose + ".glb"))
    want = world_points()

    err = max(gap(got, want), gap(want, got))
    ok = err <= TOLERANCE and bone_count > 0
    failed |= not ok
    print(f"{'ok  ' if ok else 'FAIL'} pose {pose}: {bone_count} bones, {len(got)} vertices, max error {err:.2e} m")

print("Blender import check FAILED" if failed else f"Blender import check passed ({len(poses)} poses)")
sys.exit(1 if failed else 0)
