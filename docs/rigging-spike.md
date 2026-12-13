# Rigging spike: findings and plan

December 2026. The spike answers four questions (how bones are declared, where skin weights come
from, how a rig exports, how an agent checks it), with working code behind each answer.
It is meant to be kept and grown, not thrown away, but every part of it is open to
change before rigging is called done.

Try it:

```sh
npx codeto3d render examples/rigged.ts --source weights   # one color per bone
npx codeto3d render examples/rigged.ts --pose wave        # the deformed mesh
npx codeto3d inspect examples/rigged.ts                   # "skeleton" section
npx codeto3d build examples/rigged.ts                     # glTF with a skin
```

## 1. Declaring bones

A skeleton belongs to an object. Bones are a tree; each has a head (the joint it
rotates around), a tail (its far end) and, optionally, the named parts it moves.

```ts
const rig = skeleton(
  bone("hips", { head: [0, 0.35, 0], tail: [0, 0.65, 0], parts: ["torso", "belly"] },
    bone("neck", { head: [0, 0.72, 0], tail: [0, 1.1, 0], parts: ["head", "ears"] }),
    bone("arm_l", { head: [0.26, 0.6, 0], tail: [0.42, 0.4, 0.08], parts: ["arms"] }),
    bone("arm_r", { head: [-0.26, 0.6, 0], tail: [-0.42, 0.4, 0.08], parts: ["arms"] }),
  ),
).pose("wave", { arm_l: { rotate: [0, 0, 110] } });

object("creature", body).skeleton(rig).add(
  object("hat", hat).position(0.02, 1.15, 0).attach("neck"),
);
```

In the IR (`ir.rs`) the tree is a flat list where each bone names its parent, listed
before it. That is easy to validate and to write from any language.

- **Pure engine kept.** Bones, parts and poses are generic. There is no `humanoid()`;
  a biped skeleton is user code, like `limb()` in the examples.
- **Binding by part name** reuses `shape.name(...)`, which models already have for
  `inspect`. No new geometry concept was needed.
- **Bone orientation: both ways, chosen by `orient`** (decided with the owner after
  the spike; built).
  - `"object"` (default): a bone's rest frame is the object's frame moved to the
    bone's head. Pose rotations are around the object's X/Y/Z axes, which is easy for
    an agent ("rotate Z by 110 lifts the left arm").
  - `"bone"`: the frame is also turned so Y points from head to tail, as in Blender and
    most animation tools, then twisted by `roll` degrees around the bone. Pose rotations
    are around the bone's own axes, so "rotate Y" twists a limb in place. X and Z come
    from the shortest turn from straight up to the bone, with a half turn around Z for
    bones pointing straight down: the same rule as Blender at roll 0.
  - Set it per skeleton (`skeleton(...).orient("bone")`) or per bone
    (`bone(name, { ..., orient: "bone", roll: 20 })`). `inspect` reports each bone's
    `orient` and its X/Y/Z `axes` in world space, so an agent can tell which way a
    rotation will turn.
  - Watch out: bones pointing almost straight down (legs) get X/Z axes that change
    quickly with small tilts. Use `roll` to set them, and check `axes` in `inspect`.
- **Poses** are named maps of bone -> `{ rotate, translate }`, relative to rest. They
  serve previews now and are the natural keyframes for animation later.
- **`attach`** makes a child object follow one bone rigidly (hat, eyes, a sword).

## 2. Skin weights from the shape tree

Each vertex's weights come from two distances (`rig.rs`):

1. **Part membership.** The field of a bone's parts is cut out of the shape tree, with
   every transform and space operation above them (`rig::part_field`). A vertex inside
   the part counts fully; the count fades smoothly to 0 at `blend` outside it. In a
   smooth join between two parts, vertices are near both, so both parts' bones share
   them. That is the "smoothed across blends" idea, and it works: see the weights
   preview.
2. **Distance to the bone.** It only decides between bones bound to the *same* parts:
   the mirrored `arms` part bound to `arm_l` and `arm_r`, or a chain of bones along one
   long part. The nearest bone wins; others fade out over `blend`.

Other rules: at most 4 bones per vertex, weights sum to exactly 1; bones without parts
are control bones when others have parts (they move their children only); if no bone
has parts, weights come from bone distance alone; vertices outside every part fall back
to distance and `inspect` warns about them. `blend` defaults to 8 voxels.

What we learned:

- **The first version leaked.** It weighted every bone by 1/distance². The tests caught
  the left arm bone pulling ~3% on the right shoulder. Bone distance now only
  competes inside a group of bones that share parts, so a bone can never reach the far
  side of the body. Keep a test like `rest_pose_does_not_move_the_mesh...` for any
  future weight change.
- **Strengths:** no mesh connectivity needed (works on any output, any simplification),
  deterministic, cheap (one tape evaluation per distinct part set per vertex; no
  measurable change in build time for the creature), mirrored and repeated parts work.
- **Weaknesses seen:**
  - Big rotations crease and lose volume at joints (the shoulder at 110 degrees). This
    is linear blend skinning, which glTF uses; better weights soften it but do not cure
    it. Real rigs add helper bones (twist, shoulder) - user code can do that.
  - One `blend` value per skeleton. A wide blend gives soft joins but also lets a raised
    arm pull the side of the body; a narrow one creases. Needs per-bone control.
  - Parts must be named. Unnamed geometry falls back to bone distance.
  - A part's field ignores operations *beside* it (a cut subtracted from the whole body
    is not seen by the part). Has not mattered yet.
- **Not tried:** mesh-based methods (heat diffusion, geodesic distance). They need
  connectivity and are slower. Only worth trying if part-based weights hit a wall.

## 3. Export

- The skinned mesh is a separate node at the scene root with no transform, named
  `<object>_mesh`. glTF ignores a skinned mesh node's own transform, and the validator
  warns when it has one or a parent.
- Joint nodes are children of the object's node, so moving the object (or its parents)
  moves the whole rig. Joint translations are head minus parent head.
- The mesh stays in object space, so each inverse bind matrix is the inverse of the
  bone's rest frame in object space: a move by `-head` for `"object"` bones, plus the
  inverse turn for `"bone"` bones. Joint nodes carry the rest turn relative to their
  parent joint. A test checks that every joint's world matrix times its inverse bind
  matrix is identity, and the validator still reports 0 issues.
- `JOINTS_0` is unsigned short, `WEIGHTS_0` is float. Attached objects are re-parented
  under their joint with their position made relative to it.
- **The Khronos validator reports 0 errors, 0 warnings, 0 infos** for the rigged
  example (validator 2.0.0-dev.3.10), and still for the old examples.
- **Checked in three.js and Blender** (`scripts/import-check/`, plan step 5). Each
  loads the rigged file, poses it, and compares every deformed vertex with
  codeto3d's own frozen-pose export (`build --pose`):
  - three.js 0.187: the pose is applied from the IR by independent JS code. Max error
    about 2e-7 m, for every pose, with both `orient` modes.
  - Blender 4.3 (headless): Blender turns bones on import, so each bone is moved by
    the deformation matrix three.js computed. Max error about 1e-6 m, both modes.
    Watch out: the importer adds a hidden 2 m `Icosphere` (its bone display shape);
    only visible meshes count.
  - A deliberately wrong pose gives an error over 1 m, so the checks do catch
    mistakes.
  - Not checked: Godot and Unity (not installed here).

## 4. How an agent checks it

- `render --pose <name>` renders the exported mesh deformed by a pose, with attached
  objects following their bones. (With the default `field` source it switches to the
  mesh, since the pose deforms triangles, not the field.)
- `render --source weights` colors each vertex by its bones' colors mixed by weight.
- `inspect` adds a `skeleton` section per object: each bone's parent, world head and
  tail, parts, and how many vertices it moves most; the pose names; and `attach` on
  attached objects. Warnings: a bone that is no vertex's main influence, vertices
  outside every part.
- `render --bones` (and always `--source weights`) draws each bone as a stick from head
  to tail with a dot at the joint, in the bone's weights color; parts hidden behind the
  mesh are faded.
- `inspect` also gives each bone's `touches` (vertices it moves at all), and per
  skeleton `maxInfluences` and `sharedVertices`; a `followSkin` object gets the same
  counts, and a warning when vertices are far from every bound part.

## Plan: rigging (roadmap 3)

1. ~~**Bone orientation.**~~ Done: `orient: "object"` (default) or `"bone"`, plus
   `roll`. See section 1.
2. ~~**IR version 3.**~~ Dropped: the engine is not released, so no older engine
   exists to protect. Skeletons stay optional fields in version 2. Bump the version
   only after a first release, when a format change could reach an older engine.
3. ~~**Weight control.**~~ Done: per-bone `blend` (overrides the skeleton's), per-bone
   `strength` (pull where bones overlap), and skeleton `smooth` (rounds of averaging
   along mesh edges). Per-part strength was dropped: per-bone strength plus binding a
   part to its own bone covers the same cases with one fewer idea. The far-side leak
   test still passes with smoothing on.
4. ~~**Skinning other objects.**~~ Done: `followSkin` on a child object. Each vertex is
   weighted as if it sat on the body under it (part distances are measured past the
   body's surface). In glTF the clothes mesh shares the parent's skin; a frozen pose
   export puts the deformed mesh on the child's own node.
5. ~~**Import tests.**~~ Done for three.js and Blender (`npm run check:three`,
   `npm run check:blender`; see section 3). Left: Godot and Unity, and running the
   checks in CI.
6. ~~**Agent eyes.**~~ Done: bones drawn in `render`, weight counts in `inspect` (see
   section 4).
7. ~~**Tests.**~~ Done: the `rigged` golden fixture (field, mesh, weights with bones, and
   the "wave" pose), random skeletons with clothes in the fuzzer, and CI on three
   operating systems.

## Plan: animation (roadmap 4)

1. **IR:** animations on the skeleton, as keyframes over time. A key can name an
   existing pose, so poses become the building blocks:
   `animations: { walk: { loop: true, keys: [{ t: 0, pose: "step_l" }, { t: 0.5, pose: "step_r" }] } }`,
   plus per-bone tracks for fine control. Interpolation: linear, step, cubic (the
   three glTF supports).
2. **Procedural motion stays in user code.** A TS function samples `Math.sin(...)` or a
   walk cycle into keys; the engine only sees keys. This keeps the engine pure and the
   IR language-neutral.
3. **Object animation** too: rotate a wheel or open a lid by animating an object's
   transform, no skeleton needed.
4. **Export:** glTF `animations` with samplers (times, quaternions, translations) and
   channels on joint and object nodes. Validate with the Khronos validator.
5. **Agent eyes:** `render --pose walk@0.25` (an animation at a time) and a filmstrip
   (`--frames 8`: a grid of evenly spaced times); `inspect` lists animations, durations,
   and each bone's rotation range.
6. **Tests:** sampling an animation at a key time equals that pose; exports validate;
   loops end where they start.
