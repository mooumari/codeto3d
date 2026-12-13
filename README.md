# codeto3d

Build 3D models from code. Shapes are math (signed distance fields) combined with
booleans and smooth blends, not polygons. The engine turns them into meshes and
exports standard glTF (`.glb`). It is designed for AI agents first, and for people too.

```ts
import { cylinder, object, scene, smoothSubtract, smoothUnion, torus } from "codeto3d";

const outer = cylinder(0.045, 0.1, 0.004);
const handle = torus(0.026, 0.0065).rotate(90, 0, 0).move(0.045, 0, 0);
const cavity = cylinder(0.04, 0.1).move(0, 0.005, 0);

export default scene(
  object("mug", smoothSubtract(0.002, smoothUnion(0.008, outer, handle), cavity))
    .material({ color: "#f4efe6" }),
);
```

```sh
codeto3d render mug.ts   # PNG preview grid: front, right, top, perspective
codeto3d render mug.ts --source wireframe  # the exported triangles, edges drawn
codeto3d render mug.ts --source glb   # the exported file itself, with its baked pictures
codeto3d render mug.glb --zoom handle  # any .glb file, drawn as it is
codeto3d render drum.ts --layer rust  # one material layer's mask alone: white where it shows
codeto3d render creature.ts --pose wave    # a rigged model in a named pose
codeto3d inspect mug.ts  # JSON: sizes, triangle counts, disconnected pieces, warnings
codeto3d inspect shop.ts --object counter   # only one object (and its children): quick on a big scene
codeto3d check shop.ts   # what overlaps, what almost touches, what floats
codeto3d query shop.ts --between table,chair   # how far apart, or how deep they overlap
codeto3d build mug.ts    # mug.glb
codeto3d build creature.ts --pose wave   # frozen in a pose: deformed mesh, no bones
codeto3d guides mug.ts -o mug-guides   # pictures for painting the model with an image tool
codeto3d docs            # the cheatsheet: everything on one page (start here)
codeto3d docs paint      # one topic of the API reference below, in full
```

**For AI agents:** put one line in your project's `AGENTS.md` or `CLAUDE.md`: "Use the
`codeto3d` command for 3D models. Run `codeto3d docs` first, and render to check your
work." The cheatsheet gives the conventions, every function, the commands and the
mistakes to avoid; `codeto3d docs quickstart` walks a person through a first model.

## Principles

- **Pure engine.** It provides primitives and operations only. There is no `humanoid()`
  or `limb()`. Higher-level building blocks are ordinary functions in user code
  (see `examples/creature.ts`).
- **The IR is the contract.** The TypeScript API computes no geometry. It builds a plain
  JSON tree (the scene IR). The kernel reads only that, so any language can drive it.
- **Runs anywhere.** One Rust kernel compiles to WebAssembly (browsers, Node, Bun, Deno,
  edge) and to a native binary (macOS, Linux, Windows).
- **Agents need eyes.** `render` and `inspect` let an agent check its work without a
  human looking at it.

## Architecture

```
model.ts ──(TypeScript API)──> scene IR (JSON) ──> Rust kernel
                                                    ├─ compile: IR -> SDF tree (validated) -> tape
                                                    ├─ mesh:    interval octree + dual contouring
                                                    ├─ simplify: quadric decimation, checked against the SDF
                                                    ├─ export:  glTF 2.0 binary, crease-split normals
                                                    ├─ render:  sphere-traced or rasterized PNG preview
                                                    └─ inspect: JSON report
```

**The evaluator.** The shape tree compiles to a *tape*: a flat list of instructions,
evaluated over batches of points. The tape can also be evaluated over a whole box
of space with interval arithmetic, which returns a range guaranteed to contain every
value in the box. The mesher uses this in an octree:

- boxes whose range excludes 0 provably contain no surface and are skipped, even
  under twist, bend and noise
- the tape is *specialized* to each box, dropping every part that cannot matter
  there, so a 1,600-part model only evaluates the few parts near each region
- where many parts crowd together (a ring of tentacles, each a tube of two dozen
  pieces), a 16-cell box still keeps hundreds of them; such boxes are cut again into
  4-cell boxes, each specialized when first asked, so the simplifier's many checks pay
  for a few parts (an anemone of 63 smooth tubes: 65 s to 11 s, the same mesh)

Property tests on thousands of random shape trees check that the tape matches the
reference tree evaluator (`Sdf::sample`), that intervals are sound, and that
specialized tapes match the full tape inside their box.

**Meshing.** Dual contouring finds where the surface crosses each grid edge exactly and
places one vertex per cell where the surface's tangent planes meet, so box corners and
boolean cuts come out sharp instead of rounded off. Then the mesh is simplified with
quadric decimation. Every collapse is checked against the true distance field: the moved
vertex, the changed triangles and the new edges must all stay within `tolerance` of the
real surface, so flat areas become a few large triangles and curved areas keep what they
need. Each collapse must also keep the shading right: the smooth normals blended across
every changed triangle must stay within about 10° of the true surface's normal (more
with a larger tolerance), so long thin triangles cannot smear light across a curve.
Material borders and painted color patches are kept exact. Where two sheets of surface touch inside one
voxel (thin walls, pinches), a repair pass separates them, so every edge has exactly two
triangles. Output is deterministic: the same scene always gives the same bytes. At export, vertices are split on sharp edges
(over 50°, judged on the true surface, so small rounded edges stay smooth) and on
material borders, so hard edges shade crisp and smooth areas use the field's exact
normals. Large meshes are simplified in parallel chunks. Flat-sided shapes (a box, an
extruded outline, boxes joined and cut) are made exactly from their corners instead, with no grid
at all: a 23 m rail or a floor of 22 planks takes a few hundredths of a second, not
seconds of meshing and simplifying, whatever its size.

| | Before | Now |
|---|---|---|
| mug | 407k triangles | ~1.3k |
| creature | 108k | ~2.5k |
| 1,600-part scene | 381k | ~25k |

| Path | What |
|---|---|
| `crates/core` | The kernel: IR, SDF evaluation, bounds, meshing, glTF, renderer, report |
| `crates/cli` | Native CLI (`codeto3d`), reads IR JSON |
| `crates/wasm` | WebAssembly bindings of the kernel |
| `packages/codeto3d` | TypeScript API, Node/Bun entry (`codeto3d/node`) and the CLI for `.ts` models |
| `examples` | Example models (`rigged.ts`: the creature with a skeleton and poses) |
| `docs` | Design notes (`rigging-spike.md`; `ai-textures.md`: painting a model with an AI image tool) |

## Testing

```sh
cargo test --release -p codeto3d-core     # everything below, about 20 s
```

- **Property tests** (`tests/tape.rs`): the evaluator on thousands of random shape trees.
- **Shape tests** (`tests/shapes.rs`): exactness against brute force or equal shapes,
  bounds, intervals and clean meshes for extrude, revolve, tapered capsules, torus arcs,
  slice and radial repeat.
- **Fuzzing** (`tests/fuzz.rs`): random shape trees must mesh closed and manifold, with no
  degenerate or back-to-back triangles, and simplification must stay within its tolerance;
  randomly corrupted scene files must be rejected with an error, never crash. Run longer
  with `FUZZ_CASES=4000`.
- **Rigging** (`tests/rig.rs`): skeleton errors, weights sum to 1 and split mirrored
  parts by side, the rest pose moves nothing and a pose moves only its side, the glTF
  skin layout, posed previews, frozen-pose export.
- **Import checks** (need `npm run build`): `npm run check:three` and
  `npm run check:blender` load the rigged example in three.js and in Blender (headless),
  pose it, and check every vertex against the engine's own `build --pose` output.
- **Look check** (needs `npm run build`, Chrome and Blender): `node scripts/look-check/look.mjs
  model.ts [...] --out out/look [--views iso,front,30:15,back:20:25] [--size 512]` checks each
  .glb with the Khronos glTF validator and draws it in our preview (the exact shape), in
  three.js and in Blender side by side, from the same angles (`out/look/index.html`;
  pictures are named by model and view, like `chair-iso-three.png`; a third number in a
  view is the lens angle, as in `render`). It takes 15 to 60 seconds per model.
  Blender gets a gray studio room (its stock room picture is warm and turns gray metal
  gold); three.js gets its usual room light. `npm run check:look` does the rigged example.
  Use it to compare materials with how other programs show them.
- **Film materials** (`tests/optics.rs`): clearcoat, sheen, transmission, IOR, volume,
  specular and subsurface are checked, written as glTF extensions (subsurface in extras),
  kept on baked materials, read back by `render --source glb`, warned about when they fight,
  and change the field, mesh and file previews the way they should.
- **Strands** (`tests/strands.rs`): the same strands every time (byte for byte), roots on
  the surface inside `where`, no points inside the body, `inspect` counts and warnings,
  lines with `_WIDTH` and the hair look in the .glb, read back by `render --source glb`,
  and drawn by the field, mesh and file previews, also in zoomed and clipped pictures and
  when the zoom or object is a strands-only object.
- **Warps** (`tests/warp.rs`, and in `tests/mesh_shape.rs`): a warped sphere's surface lands
  where the brushes send it, the inverse undoes the forward map, the tape matches the
  reference tree, boxes hold every value and the field never changes faster than its bound
  on random shape trees under random brushes, meshes come out closed, on the surface and
  the same every time, folding brushes are warned about, a warped part follows its bone,
  and a mesh file's look follows a move and stays on a swell (in the field preview and the
  baked textures).
- **Bands** (`tests/band_shell.rs`): a band hugs its shape only inside its angles, has a
  rounded edge, stays flush when turned, two closed lids meet with no gap, an edge that
  changes along the axis, a bone turns it in a pose, and errors.
- **Mesh files** (`tests/mesh_shape.rs`): the signed distance of a box mesh matches the
  exact box, a sphere exported by the engine comes back within its tolerance, a box with a
  hole keeps its sign and meshes closed, booleans and blends, the same bytes every time,
  the file's colors carried through a remesh (and paint over them), files kept by their
  bytes, errors and the inspect report; the file's look only on the surface the file owns
  (not on cut walls or blended-on shapes), `lookOff`, and `paint` with a `feather` fading
  its whole look in the field preview and in the baked textures.
- **TypeScript** (`npm test -w codeto3d`, after `npm run build`): the API writes the IR
  the engine expects and checks its input (`band`, `paint` feather, `meshShape` look
  options, `warp` brushes and `warpPoint`, strands, poses, materials).
- **Pictures** (`tests/pictures.rs`): pictures only on surfaces facing their projector,
  hidden spots left alone, see-through pixels, region and material limits, pictures moving
  with their shape; `guides` writes every file and each camera in `cameras.json` matches
  what its pictures show; and the round trip: the model's own colors drawn from the guide
  views and laid back onto a plain gray copy look like the original from new angles.
- **Golden tests** (`tests/golden.rs`): the scenes in `tests/fixtures` must keep their
  triangle counts, pieces, volumes and bounds, and render the same field and mesh previews.
  After an intended change, run with `UPDATE_GOLDEN=1`, look at the new images in
  `tests/golden/`, and commit them. Failures write the actual output to `target/golden-actual/`.
- **Benchmarks:** `cargo bench -p codeto3d-core --bench pipeline -- --save base`, then
  `-- --compare base` after a change.

## Getting started

The `codeto3d` command is a single program with the TypeScript runtime built in: it runs
model files itself, no Node or npm needed. On macOS or Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/mooumari/codeto3d/master/install.sh | sh
```

On Windows, download the `.zip` from the [releases](https://github.com/mooumari/codeto3d/releases)
and put `codeto3d.exe` on your PATH. From source (Rust; the repo pins its version in
`rust-toolchain.toml`): `cargo install --path crates/cli`.

```sh
codeto3d render examples/creature.ts -o creature.png
codeto3d build  examples/creature.ts -o creature.glb
codeto3d docs                      # the cheatsheet; `codeto3d docs quickstart` for more
codeto3d init                      # in your own folder: editor types + tsconfig.json
```

Model files are plain TypeScript. A model default-exports a `scene(...)`, an
`object(...)`, a shape, or an array of objects and shapes. To share parts between files,
import them with the full file name: `import { chair } from "./chair.ts"`. Model files can
import "codeto3d" and your own files, not npm packages.

The npm package (`packages/codeto3d`, built with `npm install && npm run build`, needs
Rust with the `wasm32-unknown-unknown` target, `wasm-pack` and Node ≥ 22.18) is the same
API for use from Node or the browser:

```ts
import { buildGlb, renderPng, inspect } from "codeto3d/node";
```

## API

Conventions: meters, Y up, models face +Z, angles in degrees. Primitives are centered at
the origin, and sizes are full sizes. Shapes are immutable.

**Primitives:** `sphere(r)`, `box(size | [w,h,d], round?)`, `cylinder(r, h, round?)`,
`capsule(from, to, r, rEnd?)`, `cone(bottomR, topR, h)`, `torus(majorR, minorR, arcDegrees?)`,
`ellipsoid([rx,ry,rz])`

- `capsule` with `rEnd` tapers from `r` at `from` to `rEnd` at `to` (a "round cone": two
  balls joined by straight sides; `rEnd = 0` makes a rounded point). A point on purpose
  (a claw, a horn, a tube with `radiusEnd` near 0) gets no "too thin" warning for its tip:
  only its thick end has to be wider than a voxel.
- `torus` with `arcDegrees < 360` is part of the ring, with round ends. The arc lies in
  the XZ plane, centered on +Z, `arcDegrees/2` to each side. `torus(0.5, 0.05, 180).rotate(-90, 0, 0)`
  is an upright arch over the origin.

**Profiles:** `extrude(points, depth, round?, axis?)` and `revolve(points, { smooth? })` take
a closed polygon: a list of corners, either direction around, that must not cross itself.

- `extrude([[x,y], ...], depth, round?)`: the outline in the XY plane, made thick along Z
  from `-depth/2` to `+depth/2`. `round` rounds the front and back rims without growing the
  shape; the outline's own corners stay sharp (use `.round(r)` to round everything).
  `axis` picks the direction of the thickness and what the points mean: `"z"` (default,
  points `[x, y]`, seen from the front), `"y"` (points `[x, z]`, a floor plan seen from
  above), `"x"` (points `[z, y]`, a profile seen from the side).
- `revolve([[radius,height], ...])`: spins the outline around the Y axis, like a lathe.
  Radii must be >= 0. Corners at radius 0 close the solid on the axis; an outline away
  from the axis makes a ring. `{ smooth: true }` draws a smooth curve through the points
  instead of straight edges (a vase from six points); edges along the axis stay straight
  and the curve leaves the axis flat. The curve passes through every point, so it swings
  a little past sharp turns: put two points close together where you want a tight bend.
- `curve(points, { step? })` turns the corners of a closed outline into a smooth curve
  through them (as many points as it takes to look round): `extrude(curve(pts), depth)`
  for pebbles, hulls, wings and other smooth flat shapes. Every point costs build time:
  for many small pieces (feathers, leaves) pass `{ step: 8 }` (degrees the curve turns
  between points; default 3). Two neighboring points at the same height (or the same x)
  make a flat edge: it stays straight, and the curve meets it smoothly without dipping
  past it, so a sole drawn with its bottom points at y = 0 stays on the floor. (A square
  stays a square; nudge one point to round such an edge.) If the curve swings out so far
  that the outline crosses itself, `extrude` says between which of your written points.
- `offsetOutline(points, distance, { join?, miterLimit?, lathe? })` moves an outline out
  by `distance` (in by a negative one): every side shifts that far along its normal. Use
  it for walls of even thickness: the inside of a bottle is
  `revolve(offsetOutline(profile, -wall, { lathe: true }))`, which keeps the wall `wall`
  thick round shoulders and necks (a scaled-down copy does not, and its thin spots break
  into crumbs). It works on outlines that bend both ways. Corners that open up stay sharp
  (`join: "miter"`, cut flat past `miterLimit` times the distance, default 4) or get an
  arc (`join: "round"`). Where moving in makes a part vanish (a neck thinner than twice
  the distance) it is cut away; if the outline splits in two, the larger piece stays.
  `lathe: true` is for `revolve` profiles: sides on the axis stay on it and nothing
  crosses it, so the inside still closes on the axis instead of becoming a ring.
- `roundRect(width, height, radius)` is the outline of a rectangle with rounded corners,
  centered on the origin: `extrude(roundRect(0.14, 0.08, 0.02), 0.03)`.
- `prism(sides, bottomRadius, topRadius, height)`: a straight or tapered shape with
  `sides` flat faces (a hexagonal nut, an octagonal windmill tower), centered on the
  origin, one face toward +Z. One radius may be 0 for a point (a pyramid, a gem's tip). The radii go to the corners; the middle of a flat side is
  closer, at radius × cos(180° / sides) (a post or rail meant to touch a side goes there).
- `wedge(degrees, radius, height)`: a cake slice `degrees` wide around the Y axis,
  centered on +X (turn it with `.rotate(0, angle, 0)`). Paint, cut or intersect with it
  for stripes and segments on round things: balloon gores, dial marks, a pie chart.

**From a mesh file:** `meshShape(file, { node?, scale?, look?, lookBlend?, lookOff?, lookOffFade? })` makes the triangles of a
.glb (a model from an image-to-3D tool, a scan, another program) into a solid shape. Use it
like any shape: booleans, smooth blends, paint, `on`/`avoid` for strands, `query`.
```ts
const boy = meshShape("source.glb").move(0, 0.952, 0);   // the file is centered: stand it on the floor
const dimple = sphere(0.01).move(0.08, 1.552, 0.206);
export default object("boy", subtract(boy, dimple)).voxelSize(0.004).maxTriangles(80000).textureSize(4096);
```
- `file` is read from the model file's folder (or give an absolute path, a `file:` URL, or
  the bytes). The file's bytes go into the scene, so what is kept between commands follows
  them: change the file and the object is made again; rename it and nothing is.
- `node`: only that node (a name, or a path of names: `"body/head"`) and what hangs under it.
  A wrong name lists the names the file has. `scale`: 0.01 for a file in centimeters (same as
  `.scale()`). Skinned meshes are read in the pose they are stored in.
- Inside and outside: a point is inside where the surface wraps around it more than halfway
  (its winding number is above one half). It needs no closed surface: small holes close
  over along a smooth patch, triangles that cross each other and loose shells inside do not
  matter. On a closed mesh the distance is exact.
- The file's look: its base color, roughness/metalness and normal map are read at the
  nearest point of the file's surface and baked into the new mesh's textures (they turn on
  by themselves; give a big figure `textureSize(4096)` to keep painted eyes sharp). The
  previews show it too. It covers only the surface the file's shape owns, the part of the
  final surface that comes from it: a shape blended on shows its own color, the walls of a
  cut show the plain material (as a cut into any shape does), and paint with its own
  material keeps its own look (paint that only changes the color fades the file's look out
  as it takes over). Where another shape takes over, the look fades out over `lookBlend`
  meters (default 0.002), so there is no hard line in a smooth blend. `lookOff: shape`
  switches the look off inside that shape (given in the file's own frame, before
  `.move()`); the surface there shows its own material, and the look comes back over
  `lookOffFade` meters outside it (default 0.005). Use it to clear the file's painted eyes
  where you put real ones: `meshShape("boy.glb", { lookOff: sphere(0.02).move(0.03, 1.55, 0.09) })`.
  `look: false` leaves the file's look out; the surface then takes colors and materials as any shape.
  To reshape the file gently (a smaller nose, fuller cheeks) and keep its look, use `warp`
  (see Soft push and pull below).
- Cost: every distance asks the triangles, so meshing is slower than for math shapes. A
  1.1 million triangle figure 1.9 m tall: about 0.4 s to read (tree and pictures), 45 s to
  mesh and simplify at a 4 mm voxel, a few seconds to bake. Kept between commands as usual.
- `inspect` lists each file under `meshFiles`: triangles, points, bounds, pictures, whether
  it is closed, open edges, triangles that cut through each other, and the share of spots
  where inside and outside are unclear, with warnings.

**Bands:** `band(shape, { axis, from, to, thickness, center?, zero?, gap?, round?, span? })`
is a thin shell that hugs `shape`'s surface, but only over a range of angles around `axis`
(through `center`, default the origin). Think of a slice of orange peel. Angles are in
degrees from `zero` (default forward, +Z; up, +Y, for an axis along Z), turning the way
`.rotate()` turns about the axis (around +X, positive goes from forward down). The shell
starts `gap` meters off the surface and is `thickness` thick; `round` rounds its edges (half
the thickness: a half-round edge). `from` and `to` can also be lists of `[along, degrees]`
points (along: meters from `center` along the axis), for an edge that curves; `span: [a, b]`
keeps it between two positions along the axis. Because it follows the surface and its
edges are angles, turning it about the axis through `center` (a bone with its head there)
slides it over the surface: it stays flush, with no dome or ring. Eyelids over an eyeball,
a visor over a helmet, a lid on a round box:
```ts
const upper = band(sphere(0.012), { axis: [1, 0, 0], from: -175, to: -24, thickness: 0.0016, gap: 0.0003, round: 0.0008 });
```
`examples/band-lids.ts` is a ball with two lids on bones, with `closed` and `half` poses
(`render examples/band-lids.ts --zoom 0,0,0,0.016 --pose closed`). The shell's back
edge turns with it, so a lid turned far shows the ball at the back (hidden in a head).

**Combine:** `union`, `subtract(base, ...cuts)`, `intersect`, and smooth versions
`smoothUnion(k, ...)`, `smoothSubtract(k, base, ...)`, `smoothIntersect(k, ...)`, where `k`
is the blend distance. Also available as methods: `a.smoothUnion(0.1, b)`; `a.add(b, c)`
is `union(a, b, c)` (as `Drawing.add`). An `intersect` whose parts do not overlap makes
nothing: `inspect` warns, naming it, and so does a sticker that finds nothing to land on.
A smooth blend adds material where shapes meet: two flat slabs side by side bulge their
faces near the seam. For a flat outline made of curves (a guitar body), extrude one
`curve(...)` outline instead of blending discs.
A cut must go all the way through what it should open: a slot cutter as deep as the
panel leaves a skin as thin as rounding error. Make cutters a little longer than the
wall (and a little wider than the hole you want, for a clean edge).

**Transform:** `.move(x,y,z)`, `.rotate(x,y,z)`, `.scale(s | [x,y,z])` (rotate and scale
work around the origin, not the shape's own middle: build a part at the origin, turn it,
then move it; or use `rotateAround`),
`.rotateAround(pivot, x,y,z)` and `.scaleAround(pivot, s)` (around a point, like a door on
its hinge), `.aim(from, to)` (turns the shape's +Y axis to point from `from` to `to` and
moves its origin to `from`: build a leg or spoke standing up, then aim it). Its +Y is what
points along the line, so build a plug or a bolt long along Y before aiming it.
The turn is the shortest one, so a part with a front can face any way around the line;
`.aim(from, to, { front: [0, 0, 1] })` turns it so its +Z faces as close to `front` as it can.
To tilt a whole assembly of flat parts that touch face to face (planks on battens), turn
the object (`object(...).rotation(...)`), not the shape: turned as a shape, the touching
faces no longer line up with the voxel grid and leave tiny hollows and crumbs.

**On another shape:** for parts that sit on a shape in the same object (laces and
eyelets on a shoe's top), with no heights measured by hand:
- `part.dropOnto(target, { dir?, gap?, align? })` moves the part straight down (along
  `dir`, default `[0, -1, 0]`) until it touches the top of `target`, `gap` above it.
  `align: true` also turns it so its +Y stands square on the surface under its middle.
  A flat part on a round surface touches at one point only; a small negative `gap`
  (-0.5 mm) sinks it in a little so it sits snug.
- `part.onSurface(target, { dir? })` lays a part built on a flat floor onto the
  target's top: each point of the part is raised by the height of the surface under
  it, so y = 0 becomes the surface and y = 0.002 is 2 mm above it. Laces drawn as
  tubes a little above y = 0 follow the shoe's top.

Both look at the target from above unless `dir` says otherwise: `{ dir: [-1, 0, 0] }`
slides a cannon sideways into its port until it touches. The part follows the target
when the target changes.
The target is only looked at (it is not added to the part): put it in the object too.
```ts
const upper = union(knit, overlays, tongue);
const eyelet = (x, z) => torus(0.0028, 0.0009).move(x, 0.2, z).dropOnto(upper, { align: true, gap: -0.0006 });
const lace = tube([[0.02, 0.0015, -0.03], [0, 0.0035, -0.02], [-0.02, 0.0015, -0.01]], 0.0015, { smooth: true }).onSurface(upper);
```

**Directions:** +Y is up, the model's front faces +Z, and +X is to its left as you face it
(on the right of the `front` view). Rotations follow the right-hand rule, seen from the
positive end of the axis looking back at the origin, positive angles turn counterclockwise:

| call | turns | example |
| --- | --- | --- |
| `.rotate(90, 0, 0)` | +Y toward +Z, +Z toward -Y | tips the top forward |
| `.rotate(0, 90, 0)` | +Z toward +X, +X toward -Z | turns the front to face +X |
| `.rotate(0, 0, 90)` | +X toward +Y, +Y toward -X | lifts the +X end up |

Views: `front` looks at the front (from +Z), `right` from +X (the model's left side,
with +Z, its front, on the left of the image), `left` from -X, `top` from above with the
front at the bottom of the image, `iso` from front-right-above.

**Random:** `const rnd = random(seed)` makes repeatable random numbers: `rnd()` is from 0
to 1, `rnd(a, b)` from a to b. The same seed gives the same model every build (pebbles,
moss, leaf clumps placed at random).

**Paths:** `tube(points, radius, { radiusEnd?, smooth?, closed?, steps? })` is a round tube
through points (cables, pipes, handles, tails); `smooth: true` curves through them.
`helix(radius, pitch, turns, wire)` is a coil spring around Y, starting at the origin and
rising (pitch × turns tall), not centered: move it by minus half its height to center it. `around(shape, count)`
puts `count` copies around the Y axis that may overlap (petals, touching teeth), unlike
`radialRepeat`, which is cheaper but cuts each copy at its wedge.
`beltPath(wheels, spacing)` gives evenly spaced points along a closed chain or belt
wrapped around wheels in a plane, listed counterclockwise (`{ at: [x, y], radius,
inside? }`; `inside: true` for a tensioner the belt runs past on its outside). The
spacing is stretched a little so a whole number of links closes the loop. Each point
has `at` and `angle` (the way the belt runs there). It returns `{ points, length,
spacing }`: `beltPath(wheels, 0.0127).points.map(p => link.rotate(0, 0, p.angle).move(p.at[0],
p.at[1], 0))` lays a chain of links drawn along +X; turn the result into the wheels' plane.
For a flat belt, `.band(thickness)` gives its `outer` and `inner` outlines:
`subtract(extrude(b.outer, w), extrude(b.inner, w))` (keep the spacing small, a few mm, so
the outlines follow the wheels closely).

**Text:** `text(str, { height?, weight?, spacing?, align?, depth?, font? })` writes letters
made of round strokes (or, with `font`, filled letters from a real font: see Fonts below), standing in the XY plane and read from the front (+Z), first
baseline at y = 0, centered on x = 0 unless `align` says otherwise. It has A-Z, 0-9 and
common signs; lowercase is drawn as small capitals; `"\n"` starts a new line. `height`
is the capital height (default 1), `weight` the stroke thickness as a share of it
(default 0.12). With `depth` the letters are that thick, with flat front and back faces
(raised letters on a panel, or a deep paint region that reaches a surface a little in
front of or behind z = 0); without it the strokes are round and only `height * weight`
thick. `.rotate(-90, 0, 0)` lays text flat facing up (letter tops toward the back, read
from the front), for keys, dials and lids. Use it as a shape, as a cut
(`subtract(panel, text(...))` for engraving), or as a `paint` region for printed labels,
moved to cross the surface. Each letter costs a few capsules, so keep labels short, and
make strokes at least 2 voxels thick (`height * weight >= 2 * voxelSize`). An object made
of a text (moved, turned or colored) expects one piece per letter, so it does not warn
about separate pieces. Zero is a narrow oval, letter O a round one.

**Space operations:** `.mirror("x" | "xz" | …)`, `.repeat(spacing, count)`,
`.radialRepeat(count)`, `.twist(degPerUnit)` (around Y), `.bend(degPerUnit)` (along X;
positive values curl both ends down toward -Y, like an arch; negative values make a U)

- `.mirror("x")` keeps what is on the +x side and copies it onto the -x side (what was
  on the -x side is replaced). Build the half on the + side.
- `.bend(degPerUnit)` turns each point around the Z axis, more the farther it is along X.
  It bends around a circle of radius `57.3 / degPerUnit` (600 degrees per meter: 9.5 cm).
  Parts farther than that from y = 0, on the arch side (above for positive values, below
  for negative), fold inside out and grow extra "wings"; parts turned more than half a
  turn wrap round. `inspect` warns about both. Build the shape around y = 0, bend it,
  then move it into place.

- `.radialRepeat(count)`: `count` copies around the Y axis, `360/count` degrees apart.
  Copy 0 is the shape where it already is, so move it off the axis first:
  `box(0.1).move(0.5, 0, 0).radialRepeat(8)`. Each copy must stay inside its own wedge
  (`360/count` degrees wide, centered on the copy); parts that reach into a neighbor's
  wedge get cut off at the wedge edge (`inspect` warns). Use `around` when copies must overlap.
- `.repeat(spacing, count)`: a grid of copies centered on the origin. Each copy owns a cell
  `spacing` wide around its center, so build the shape centered on the origin and keep it
  within half the spacing; parts past the cell get cut off (`inspect` warns). Repeat first,
  then move: `key.repeat([0.02, 0, 0.02], [13, 1, 5]).move(0, 0.01, 0)`. The other order,
  `.move(...).repeat(...)`, puts the shape outside its own cell and leaves one copy or none
  (`inspect` warns). Copies of flat-sided parts are made exactly from their corners, and
  copies apart from each other are made once and placed, so a repeat costs about as
  much as one copy. On an axis with
  count 1 the spacing is not used (0 is fine); more than one copy needs a spacing above 0.

**Soft push and pull:** `shape.warp(brushes)` (or `warp(shape, brushes)`) reshapes a shape
gently, like a sculptor's soft "move" and "inflate" brushes: a smaller nose, fuller cheeks,
a wider head on a model loaded with `meshShape`, without building it again. Each brush acts
inside a soft ball around `at`: fully in the middle, fading smoothly to nothing at its
edge, so the surface stays smooth (no bumps, no seams) and keeps its curve where the brush
starts. `radius` is one number, or one per axis for an egg shape (a cheek, a brow); `turn`
(degrees, as `.rotate()`) turns the egg and a scale's axes. Brushes act one after the other,
each on what the ones before made. Positions are in the shape's own frame (before `.move()`).
```ts
const face = meshShape("source.glb").warp([
  { kind: "scale", at: [0, 0.50, 0.21], radius: [0.04, 0.035, 0.05], by: 0.8 },       // smaller nose
  { kind: "swell", at: [0.09, 0.47, 0.17], radius: [0.05, 0.04, 0.04], by: 0.004 },   // fuller cheek
  { kind: "scale", at: [0, 0.55, 0], radius: 0.3, by: [1.05, 1, 1] },                  // a wider head
  { kind: "move", at: [0, 0.42, 0.18], radius: 0.06, by: [0, -0.005, 0.003] },          // chin down
]);
```
- `move`: pushes what is inside by `by` ([x, y, z] meters, the whole amount in the middle).
- `scale`: makes what is inside bigger or smaller around `at`: `by` is a factor (0.8:
  smaller) or one per brush axis.
- `swell`: moves the surface out along its own normal by about `by` meters (in, if
  negative): fills a hollow or a dent, puffs a cheek. "About": the brush's weight is read
  where the surface ends up, so 3 cm out on a 20 cm brush is 97% of it.
- A brush must not fold space over: a move longer than about half the radius along it, a
  scale above about 1.96, or a swell above about half the smallest radius makes the surface
  crease or split. `inspect` warns, naming the brush and the most it may be (split a big
  change into two brushes, or make the radius bigger).
- A mesh file's painted look moves with the surface: a moved or scaled spot reads the file
  where it came from, and a swollen surface counts as the file's own (its paint stays).
  `lookOff` regions move with it too.
- Place other parts where the warp takes their spot: `warpPoint(face, p)` gives where the
  point `p` (in the shape's frame) ends up, `warpVector(face, p, v)` how a small arrow at
  `p` turns and stretches (normalize it for a direction). Pass the shape `warp()` returned
  (under `.material()`, `.color()` or `.paint()` is fine) or the list of brushes. Swells move
  no points: a point on a swollen spot stays where it is. Eyes, lids, bones and hair guides
  placed with `warpPoint` follow the sliders; strands grown `on` a warped shape follow by
  themselves.
- It works on any shape or subtree (booleans, blends, bands, bones and poses), and the
  brushes are part of the shape, so what is kept between commands is made again when they
  change. Cost: each brush asks a few weight sums per point (where a point came from is a
  short search along one number), small next to a mesh file's own distance. `inspect` lists
  each warp under `warps`: its brushes (with `fold`: below 1 is safe), and `stretch`, how much
  faster than a true distance its field can change.
- How it stays safe: the field asks the shape where each point came from (exactly, by a
  search the brushes make one-dimensional), so it is smooth wherever the brushes are. It is
  not a true distance where space is stretched, so the engine works out from the brushes
  how much faster it can change (its Lipschitz bound) and every search and preview steps by
  that; boxes of points map through each brush conservatively, so meshing never misses a
  piece. There is no smoothing (relax) brush: that needs the shape at many points per
  point; fill hollows with `swell` instead.

**Cut:** `.slice(normal, offset = 0)` cuts with a flat plane and keeps the side away from
the normal. The normal need not be unit length: it is scaled to length 1 first, and
`offset` is the plane's distance from the origin along it. Everything where
`dot(point, unitNormal) > offset` is removed. `sphere(1).slice([0, 1, 0])`
is the bottom half of a sphere. Order matters with `shell`: `shape.shell(t).slice(...)`
opens the hollow (a bowl); `shape.slice(...).shell(t)` seals it again with a wall on the cut
(a closed, hollow half: hidden inside, it only costs triangles).
The cut is in the shape's own frame, before later moves: `cylinder(...).slice([0, 0, -1], -0.2)`
built at the origin keeps nothing. A slice that leaves nothing gets an `inspect` warning
naming the part.

**Surface:** `.round(r)`, `.shell(thickness)`, `.displace(amplitude, frequency, seed?)`,
`.color("#rrggbb")` (inner colors win; colors blend across smooth joins)

- Inner colors win, and a material with its own `color` counts as an inner color:
  `box(...).material(leather).color("#6b1a1a")` stays the leather's color (`inspect` warns
  that the `.color()` changes nothing). To give a material's finish (roughness, pattern)
  another color, put the color inside it: `box(...).color("#6b1a1a").material(leather)`.
  An outer color still colors every part under it that has no color of its own.

- `.round(r)` grows the shape by `r` on every side while rounding its edges.
- `.shell(t)` keeps a wall of thickness `t` inside the old surface: the outside does not
  move. Ends stay closed (a shelled cylinder is a sealed can, not a ring): for a band or
  pipe, `subtract(outer, inner)` with a longer inner cylinder. For a strap lying on a body, grow first and then hollow: `head.round(0.01).shell(0.012)`,
  then `intersect` it with the strip where the strap goes.
- `.displace(a, f)` moves the surface in and out by up to `a`, with a bump every `1/f`.
  Bumps under 4 cells across stay in the mesh one by one (very heavy, slow to make): the
  engine warns at once. Show finer bumps as a material pattern instead.

**Paint:** `shape.paint(region, blend = 0)` (or `shape.paint(region, { blend?, feather?, cover? })`) colors the surface where it is inside `region`,
without changing the shape: stripes, windows, eyes, labels. Give the region its look with
`.color()` or `.material()`. The border is a clean line along the region's edge (the mesh
gets vertices right on it); `blend` fades it out over that distance beyond the region
(inside it stays full color, so a thin stripe keeps its color). A region's color fades;
its material (shine, metal, pattern) switches at the region's edge. Later paints go
on top. `hull.paint(box([9, 0.05, 9]).move(0, 0.4, 0).color("#ffffff"))` paints a white
waterline.
- A soft edge for the whole look: `paint(region, { feather: 0.01 })`. Past the region's
  edge, everything the region brings (color, shine, metal, pattern, and a mesh file's look
  under it) fades away over `feather` meters, so a shiny metal patch melts into matte skin
  instead of stopping at a line. It works on any shape, mesh files too, and shows the same
  in the field preview, the exported mesh and the baked textures (it turns textures on).
  Give `blend` (only the color fades) or `feather`, not both; pictures fade with their own
  `fade` instead.
- The region is a 3D volume: it must cross the surface to show (a flat decal sitting just
  above a face paints nothing; sink it in). It paints every surface inside it, so inner
  walls of a cup get painted too; subtract or slice the region to keep it on one side.
  For a logo, text or any drawing on a curved face, a `sticker` (below) needs neither.
- Lines that follow a curved surface: paint with a thin slab that crosses it
  (`box([0.004, 1, 1])` turned and moved where the line goes): wrinkles, seams, panel
  lines. Keep the slab at least 1.5 voxels thick.
- `inspect` warns about a region that touches none of the surface it paints (turned about
  the origin away from the part, or moved off it), and about thin line slabs (mortar
  joints) where one lies flat along a face instead of crossing it: the whole face gets
  painted there, not a line.
- `.color()` on a region changes only the color, not the glow: a glowing region needs
  `.material()` with `emissive` (a screen on a dark case).
- The region's own `.material()` or `.color()` (put on the whole region, with only moves
  and turns after it) colors all of it, even a shape that has materials of its own: a
  tool's shape made of steel and wood, painted on a board with `.material(shadow)`, comes
  out all shadow. Without one, the region keeps its inner materials (a two-color badge).
- Holes by paint: a region with a material of `opacity: 0` cuts a see-through hole in the
  surface (moth holes and tears in a sail, a window in a thin sheet): the export, the mesh
  and the field previews all show through it. The shape itself stays whole (`check` and
  collisions still see it); subtract a shape to really cut it.

**Drawings:** `drawing()` starts a flat 2D drawing for painted lines, scrolls, pinstripes,
borders and ornaments. Add pieces (each returns a new drawing): `.line(points, width,
{ widthEnd?, smooth?, closed?, steps? })` (`width` is the full width; `widthEnd` tapers it),
`.spiral(center, radius, turns, width, { start?, clockwise?, inner?, widthEnd? })` (a
scroll's curl, winding inward), `.leaf(from, to, width)` (a pointed leaf, petal or flame),
`.dot(at, size)` and `.fill(points)` (a filled outline; `curve()` makes it smooth; or a list
of outlines filled together, as fonts do: an outline inside another running the other way
round is a hole, outlines running the same way join). Copy and
place parts with `.add(...others)`, `.move(x, y)`, `.rotate(degrees, pivot?)`,
`.scale(factor)` and `.flip("x" | "y")` (mirror: `half.add(half.flip("x"))` is a symmetric
ornament). `.shape(depth, axis = "z")` turns it into a shape: a stamp `depth` thick
centered on the plane. `axis`: `"z"` faces front; `"y"` lies flat and reads the right way
round from above, its top toward the back (the drawing's `[x, y]` lands on `[x, -z]`, so
text on a table, a map or a lid reads for someone standing in front; unlike `extrude`'s
`"y"`, whose points are `[x, z]`); `"x"` faces the side. Paint with it where it crosses a face
(`tin.paint(art.shape(0.004).move(0, 0, front).material(gold))`), subtract it to engrave,
or add it for raised lines. A drawing is one shape however many pieces it has, so a
machine covered in gold scrolls stays fast (hundreds of tubes or capsules as a paint region
make every preview and export many times slower). Keep lines at least 1.5 voxels wide
when they change the shape; as paint they can be thinner (textures carry them: when
any texture is baked, an object with painted lines under two cells wide bakes too). See
`examples/tea-tin.ts`.

**Stickers:** `shape.paint(sticker(drawing, { from, toward, up?, fade? }).material(m))` lays
a drawing (or `font(...).text(...)`) on the surface like a slide projector at `from`, aimed
at `toward`, throws it: logos, labels and lettering on curved faces.
```ts
const logo = font("arialbd").text("VELO", { height: 0.009 });
shoe.paint(sticker(logo, { from: [0, 0.05, -1], toward: [0, 0.05, -0.14] }).material(white));
```
- It goes only on the first surface the projector meets, so there is no depth to guess on
  a curved face, and it reaches at most halfway into the part: the back of a thin wall
  stays clean. Only the painted shape counts (another part in front does not block it).
- The drawing keeps its size in meters; its origin (0, 0) lands on `toward`, x runs right
  and y up as seen from `from` (so text reads the right way from there, no `flip`). `up`
  is up in the drawing (default +Y; -Z when aiming straight down).
- Round a curved side it stops where the surface turns more than `fade` degrees (default
  80) from the projector, instead of stretching thin. At a sharp crease (35 degrees or
  more, also a small rounded one) it stops too, when the face beyond turns well away from
  the projector: thrown at the side of a sidepod, the tops of the letters no longer land
  stretched on the ledge above. `inspect` says how much was left out; to go round the
  crease, use one sticker per face. Its edges are as crisp as other
  paint (the mesh gets vertices on them).
- A sticker is paint only: give it `.color()` or `.material()` and pass it to `.paint()`
  (not moved, joined or cut). `from` and `toward` are in the painted shape's frame. If the
  projector meets nothing it can paint, the build says so.

**Fonts:** `font(nameOrPath)` loads a TrueType font: a name installed on this computer
(`"arial"`, `"arialbd"`, `"DejaVuSans-Bold"`: the file's name without `.ttf`), a file path
(relative to where you run the command), or the file's bytes. `.ttf` and `.ttc` files work;
CFF `.otf` files do not (the error says so). `f.text(str, { height?, spacing?, align?,
lineHeight?, kerning?, maxWidth? })` returns a `Drawing` of filled letters with their holes, any
character the font has (accents, `&`, `@`, `ß`, `€`; a character it lacks, or draws as
nothing, is an error that names it): first baseline at y = 0, centered
on x = 0 unless `align` says otherwise, `height` the capital height (default 1),
`spacing` extra space as a share of it, `lineHeight` the distance between baselines as a
share of it (default: the font's own), with the font's pair spacing unless `kerning:
false`; with `maxWidth` (meters) text wider than that shrinks to fit (a name on a plate).
`f.width(str, opts)` measures a line before placing it. A paint region paints every surface
inside it: letters cut deeper than a thin sign is thick come out on its back too, mirrored.
Keep the region to the front (`.shape(depth)` with depth under the sign's thickness, its
middle on the front face), and for words on both sides paint a second region on the back
with its own text turned round (`.rotate(0, 180, 0)`), each only as deep as half the sign. Like any drawing it can be
moved, turned and added to ornaments before `.shape(depth)`:
`sign.paint(f.text("BÄCKEREI", { height: 0.08 }).shape(0.01).move(0, 1.2, front).material(gold))`.
`text(str, { font: "arial", height, depth? })` is the same as a shape (depth defaults to
`height * 0.12`), for raised or engraved letters. Painted letters are only as sharp as
the mesh unless textures are on: for print smaller than a few voxels use
`settings({ textures: true })` or `.textures(true)` on that object and, for fine print
on a big part, `textureSize(2048)` (which bakes the object too).
Raised or cut letters need a voxel size of at most half their thinnest stroke
(`object(...).voxelSize(...)`).

**Pictures:** `shape.paint(image(file, { from, toward, size, up?, perspective?, region?,
material?, fade?, opacity?, roughness?, metallic? }))` lays a PNG or JPEG (a file path, or
the file's bytes) on the surface like a slide projector standing at `from` and aimed at
`toward`: labels, logos, photos, printed patterns.
```ts
const label = image("label.jpg", { from: [0, 0.075, 0.5], toward: [0, 0.075, 0], size: 0.12,
  material: steel, roughness: 0.6, metallic: 0 });
export default object("kettle", body.material(steel).paint(label));
```
- `size` is the picture's width in meters, or `[width, height]` (default height: from the
  picture's own proportions). The picture goes straight, the same size at every distance;
  `perspective: true` spreads it from `from` like a real projector, `size` measured at
  `toward`. `up` is up in the picture (default +Y; -Z when aiming straight down).
- Only surfaces facing the projector get it: full when facing it squarely, fading out from
  about half of `fade` (degrees, default 80) to nothing at `fade`, never on the back. On a
  round kettle a flat label fades toward the sides instead of smearing. Nothing that
  something else hides from the projector gets it (a spout in front of the body throws a
  gap), and only the painted shape does (the spout gets it only if it is part of that shape).
- Transparent pixels (PNG alpha) leave the surface as it was, so a round logo needs no box
  around it. `opacity` fades the whole picture. `region` (a shape, as in `paint`) and
  `material` keep it to part of the surface. `roughness` and `metallic` change the surface
  where the picture covers it: a paper label on polished steel should not shine like steel.
- `from`, `toward` and `region` are in the painted shape's own frame: moving or turning the
  shape (or its object) takes the picture along. Copies made by `mirror`, `repeat` and
  `radialRepeat` do not get it (only the original); paint each placed copy instead.
- Pictures go on top of everything else on the surface (paint, patterns, layers). They show
  in `render` (the exact shape) and are baked into the .glb's textures, which turn on by
  themselves; `--source mesh` and `glb` draw the baked textures, `wireframe` does not.
- The picture is read at the size it lands at: a 2000-pixel photo on a 3 cm label is
  averaged down instead of flickering. A label needs about as many pixels as the texture
  gives it (see Textures: `textureSize`).

**Painting with an image tool:** `codeto3d guides model.ts -o folder [--views
front,right,back,left,top,iso] [--size 1024]` draws the model from each view with the same
cameras as `render` and writes, per view: `<view>.shaded.png` (the preview), `<view>.color.png`
(the surface's own colors, no light, transparent background), `<view>.normal.png` (which way
each pixel faces, in the camera's frame: red right, green up, blue toward the camera),
`<view>.depth.png` (near white, far dark, background black), `<view>.material.png` and
`<view>.object.png` (a flat color per material and per object), and `cameras.json` (each
camera exactly: position, direction, up, right, lens angle (0: none) and width, picture size,
the depth range, and the mask colors with their names). A view like `30:15` is written
`30_15_35` in file names. Pictures painted from those views (an AI image tool given the
guides, or a person in a paint program), saved as `<view>.png` (or `.jpg`) next to
`cameras.json`, go back on the model with `fromViews`:
```ts
const views = fromViews("kettle-guides");
export default scene(object("kettle", kettle.paint(views)).add(object("handle", handle.paint(views))));
```
- Each spot takes its color mostly from the view that sees it most squarely (a view at 60°
  counts a sixteenth of one facing it), blending smoothly from one view to the next, so there
  are no seams. Spots no view sees (under a handle, the bottom when there is no bottom view)
  keep their own color. Spots a view sees past something in front are not taken from it.
- Options: `views` (only these), `files` (the picture names, `{view}` for the view: default
  `{view}.png`, else `.jpg`, `.jpeg`), and the same `region`, `material`, `fade`, `opacity`,
  `roughness` and `metallic` as `image`. Paint each part with the views that apply to it:
  `body.paint(fromViews("guides", { material: steel }))`.
- The cameras are in the world: `fromViews` places them there whatever shape you paint,
  so paint the model where it stood when the guides were made (moving an object later
  leaves its pictures behind).
- Without Node (a browser), pass the cameras and pictures: `fromViews({ cameras, pictures:
  { front: bytes, ... } })`. From code: `guides(model, { views?, size? })` in `codeto3d/node`
  returns the files. See `docs/ai-textures.md` for what to ask an image tool for.

**Materials:** `const steel = material({ name?, color?, metallic?, roughness?, emissive?,
emissiveStrength?, opacity?, ...film options })`, then `shape.material(steel)` or `object.material(steel)`.
`emissive: "#rrggbb"` makes a surface glow (screens, lamps; previews show it with a faint
halo, but three.js and Blender draw none unless the app adds bloom, and `emissiveStrength`
above 1 turns the glow white there); `opacity` below 1 exports with alpha blending (glass, water; previews show what is
behind one layer of it, and it casts no shadow there).
Two materials with the same `name` and the same settings are one (a helper may make its
material each time it is called); with different settings they are an error.
**Film materials** (all optional, all off by default): these change how light meets the
surface, for the soft, glowing look of animated films.

| Option | What it does | Use it for | In the .glb |
|---|---|---|---|
| `clearcoat` (0 to 1), `clearcoatRoughness` (0 to 1) | a clear varnish on top: a second, sharper shine | lacquer, car paint, wet lips, glossy toys | `KHR_materials_clearcoat` |
| `sheenColor`, `sheenRoughness` (0 to 1) | a soft glow toward the outline; the color's brightness is the strength (`"#333333"` faint) | velvet, knit cloth, felt, hair | `KHR_materials_sheen` |
| `transmission` (0 to 1) | light passes through, tinted by `color`; unlike `opacity` the surface keeps its shine | glass, water, an eye's cornea | `KHR_materials_transmission` |
| `ior` (1 to 10, default 1.5) | how much the see-through body bends light (water 1.33, cornea 1.376) | glass, eyes | `KHR_materials_ior` |
| `thickness` (meters), `attenuationColor`, `attenuationDistance` (meters) | thick glass gets the attenuation color deeper inside | colored glass, juice, honey | `KHR_materials_volume` |
| `specular` (0 to 1, default 1), `specularColor` | how strong the plain (non-metal) shine is, and its tint | lower for skin (0.8) and cloth (0.5) | `KHR_materials_specular` |
| `subsurface` (0 to 1), `subsurfaceColor`, `subsurfaceRadius` (meters, default 0.005) | light goes under the surface and comes out nearby, turning `subsurfaceColor` (default a red, `"#ff7c59"`) on the way: soft shadows with colored edges, thin parts glowing with light behind them | skin, wax, marble, milk, leaves | `extras.codeto3d.subsurface` (see below) |
| `hair: { rootColor, tipColor, variation, radialRoughness, coat }` | for strands: the color fades from `rootColor` to the material's `color` to `tipColor`; each strand a little lighter or darker (`variation`, 0 to 1, default 0.15); `radialRoughness` (default 0.3) and `coat` (0 to 1, a shiny coat as on fur) shape the shine; `roughness` is how wide the shine is along the strand | hair, fur | `extras.codeto3d.hair` (colors in linear RGB) |

They are plain numbers on the material in the file, never baked into textures, so a
material with a pattern keeps them. Use `transmission` or `opacity`, not both (`inspect`
warns, and also when a setting does nothing: `clearcoatRoughness` without `clearcoat`,
`thickness` without `transmission`, subsurface on a metal). `inspect` lists every
material that uses them under `materialOptics`. Previews show each in a simple, fast way,
not as a film renderer would: varnish as a second sharp highlight, sheen as a soft
brightening at the outline, transmission as see-through with a tint and a highlight, and
subsurface as light wrapping past the shadow line in its color, softer shadows, and thin
parts (ears) glowing with the rim light behind them.

Skin, for example: `material({ color: "#f2c3a2", roughness: 0.46, specular: 0.84,
subsurface: 0.38, subsurfaceColor: "#ffa27c", subsurfaceRadius: 0.006 })`; an eye's
cornea: `material({ color: "#ffffff", roughness: 0, transmission: 1, ior: 1.376 })`
(`examples/film-head.ts` uses them all).

*Why subsurface goes in `extras`:* glTF has no finished extension for light under the
surface. `KHR_materials_diffuse_transmission` is the nearest, but it means light passing
diffusely *through* a thin surface (a leaf, a lamp shade), not light spreading a few
millimeters under skin; written for a closed head it would make viewers that know it
light the whole head from behind. So the engine writes `{"codeto3d": {"subsurface":
{"weight", "color" (linear RGB), "radius" (meters)}}}` into the material's `extras`, where
other programs keep it untouched.

*In Blender:* its glTF importer (4.3) reads clearcoat (Coat), sheen (Sheen, weight 1, tint
= the sheen color), transmission, IOR, volume (a Volume Absorption node) and specular
(Specular IOR Level = specular / 2, Specular Tint) by itself, and keeps `extras` as custom
properties. Run `scripts/blender/apply-extras.py` after importing to turn those into the
Principled BSDF's Subsurface Weight, Radius (the color, brightest channel 1) and Scale
(the radius in meters); it also lets shadow rays pass through thin see-through sheets
(transmission with no `thickness`), since Cycles has no caustics and a clear shell such as
a cornea would otherwise cast a dark shadow:
strands (lines marked `extras.codeto3d.hair`) become real Blender hair (a Curves object,
each point's radius from `_WIDTH`) with a Principled Hair material (Chiang model, root to
tip, the `hair` look's settings). The color is set the way real hair gets it, as melanin
and melanin redness (plus a tint for a color no hair has), worked out from a measured table
so the hair looks like the color you asked for next to a flat card of it; Blender's direct
color mode makes hair much lighter and redder than asked. `hair-swatches.py -- check out.png`
draws both side by side, each beside a flat card of the color (top row melanin, bottom
row direct color); dark hair still looks lighter than its card, because of its shine. Render them in Cycles with
`scene.cycles_curves.shape = "THICK"`, and without the denoiser, which smears thin strands
into a smooth sheet (more samples instead):
`blender --background --python scripts/blender/apply-extras.py -- model.glb out.blend`, or
from your own script after the import:
`runpy.run_path("scripts/blender/apply-extras.py")["apply"]()`. `world_bounds()` from the
same file gives the box `(lo, hi)` around what is drawn, in the world: meshes posed by their
bones, and the hair. Blender's own `bound_box` of a rigged mesh is the mesh before the bones
move it, so frame a camera or stand a model on the floor with `world_bounds()` instead
(the command line prints it after the import).
three.js reads all the KHR extensions above with `MeshPhysicalMaterial` and ignores the
subsurface.
**Patterns:** `material({ color, pattern: { kind, color2?, scale?, axis?, bump?,
amount?, roughness2?, seed?, space? } })` gives a surface a real-world look instead of flat paint:
`wood` (rings around `axis`, with fine streaks along it; give a plank the axis of its
length), `brushed` (fine lines along `axis`, for steel and aluminium, or any fine streaks: fruit
skin, satin), `spun` (fine
circles around `axis`, for turned or spun metal: knobs, pans, lids), `fabric` (woven
threads), `stone` (mottled with speckles), `rust` (blotches of `color2` on the metal,
rougher there), `grain` (a soft, uneven surface: clay, leather, plaster), `scales`
(overlapping scales in rows across `axis`, each row lying over the top of the one below and
hanging toward -`axis`, with a dark gap along each free edge: a dragon, a fish, a lizard,
roof shingles; `scale` is the row spacing, default 1.5 cm) and `hair`
(strands that start at the crown, `axis` out from the middle of the part, and run down over
the surface like lines of longitude on a globe, gathered in clumps with dark gaps between
them, so hair does not read as a smooth helmet; `scale` is the clump width, default 4 mm;
where the strands would run into the surface, as on a forelock facing forward, the clumps fade), and `bricks`
(see below). `color2`
is the second color (default: a darker shade); `scale` is the feature size in meters
(ring, line or thread spacing; default per kind, from 2 mm for brushed lines to 3 cm
for rust blotches); `bump` sets how deep the little bumps look (0 flat, 1 default);
`amount` sets how much of `color2` shows (0 none, 0.5 default, 1 nearly all: light or
heavy rust).
Each part gets its own pattern, which moves and turns with it: `axis` is a direction in
each basic shape's own frame (before that shape is moved or turned), so one wood material
keeps the grain along every leg and rail of a chair, however each is turned. A cylinder's
own axis is y, so `spun` rings on a lens or knob made of a turned cylinder use `axis: "y"`.
The same goes for a `revolve`, a cone and a torus: they turn around their own y, so a
`spun` pattern on them takes `axis: "y"` even when the shape is turned later. A lens barrel
built as `revolve(profile).rotate(90, 0, 0)` points along z, but its rings still need
`axis: "y"`; `axis: "z"` there gives wood-like streaks (`inspect` warns).
A hollow box (`shell`) is one shape: its walls that face along `axis` show end-grain
rings. Build a cabinet from separate panels (each its own box, turned as needed) and
each panel gets grain along its length. `space: "world"` instead runs one pattern through the whole scene. Patterns finer than a pixel (or a texture pixel) fade to their
average shade instead of flickering, so pick a `scale` people can see at the size the
model is viewed: a 3 mm weave is invisible on a whole sofa at 512 pixels.
`render` (the exact shape) shows them; the export bakes them into textures, which turn
on by themselves when a material has a pattern. For example:
`material({ color: "#b07a45", roughness: 0.55, pattern: { kind: "wood", color2: "#6b3f1d", axis: "x" } })`.
**One material, grain turned per part:** `shape.material(oak, { axis: "x" })` (or
`object(...).material(oak, { axis: "x" })`) uses `oak` with its pattern changed for that
shape or object only, so planks running along x and posts standing up share one wood
with the grain along each, and a color change to `oak` reaches both. Any pattern setting
but its `kind` can be changed this way (`axis`, `scale`, `seed`, ...). It is
`oak.with({ axis: "x" })` underneath: a material of its own in the file, named after the
first (`oak_axis-x`); the same change gives the same material again
(`examples/plank-door.ts`).
**Bricks and cut stone:** `pattern: { kind: "bricks", size: [w, h], mortar?, offset?,
jitter?, vary?, color2? }` lays blocks `w` wide and `h` high (meters; default [0.2,
0.065], a brick) in rows across `axis`, with `mortar` meters of mortar between them
(default 1 cm; 0 for dry stone), each other row shifted `offset` of a block (default
0.5; 0 stacks them). Each block gets its own shade (`vary`, 0 to 1, default 0.3: how
much they differ), its edges are rounded and the mortar is sunk in (the bumps), in
`color2` (default a light gray). `jitter` (0 to 1, default 0) makes the joints uneven:
0.5 or more reads as ashlar. Rows run around `axis` (default up): on a flat wall they
run straight along it, and on a round tower (a cylinder, which is centered on its own
axis) they go round it with a whole number of blocks, so no seam shows; a face looking
along `axis` (a wall's top, a floor) gets the blocks laid flat. Give big cut stones
`size: [0.6, 0.35]`. No mortar lines to paint by hand (`examples/bricks.ts`).
**Wear and dirt:** `material({ ..., wear: { color?, metallic?, roughness?, width?, amount?,
chips?, chipSize?, seed? }, dirt: { color?, roughness?, width?, amount?, seed? } })`. Wear rubs the surface
off in chips along edges, corners and rims (anywhere it turns sharply outward), within
`width` meters of the edge (default 3 mm): painted metal gets `wear: { color: "#9a9a9a",
metallic: 1 }`, old wood `wear: { color: "#c8a070" }`. `chips` (default 1) gives
sharp-edged flakes; 0 gives a soft rubbed fade instead (handled wood, polished brass), and
between mixes the two. `chipSize` is the flake size in meters (default 1.5 times `width`):
bigger for big flakes, smaller for fine speckles. Wear's `amount` (0 to 1, default 0.5) is
about how much of a sharp edge wears: 0.2 a few chips, 0.5 most of it, 0.9 all of it and
the softer curves around. Dirt darkens spots that are
shut in: creases, seams, inside corners, gaps, and where the object meets another one
(a box standing on a floor). `width` (default 1 cm) is how far it looks: a spot with
something in the way within `width` gets dirt, more the closer it is, so a deep slot gets
more than a shallow groove. `color` defaults to a dark gray-brown. `amount` (0 to 1,
default 0.5) sets how much: at 0.5 a spot gets as dirty as it is hidden, at 1 twice that. Smooth curves wider than `width` stay clean,
so a round tank wears only at its rims, and rods and handles thinner than about 5 times
`width` stay painted instead of wearing all over. Thin walls and sheets (a hull, a tub, sheet
metal) still wear at their edges, rims and steps. Both work with or without a pattern, show in
`render`, and turn textures on like patterns do.

**Layers:** `material({ ..., layers: [{ name?, color?, metallic?, roughness?, pattern?,
opacity?, bump?, blend?, alpha?, mask? }, ...] })` stacks fills on top of the surface (after pattern, wear
and dirt), each where its mask says, like layers in a texture painting program. A layer
changes only what it sets (no `color`: the color under it stays). `opacity` (default 1)
lets some of what is under show through; `pattern` puts a pattern inside the layer (one
pattern through the scene); `bump` (meters, e.g. 0.0004) makes the layer stand up so its
borders catch the light like thick paint (negative: sunk in, like an etched line; the shape
does not change). `blend: "multiply"` darkens and tints what is under the layer instead of
covering it (grime, water stains, tea stains, a dark wash in carved lines; white changes
nothing). For dust, keep the normal blend: dust lightens and dulls. On a see-through material
(`opacity` below 1), a layer's `alpha` (0 to 1) sets how solid the surface is where it shows:
dirt, frost or paint on glass (`alpha: 0.9`). A hollow glass (a bottle, a dome) has an
inside face too, and Blender draws both: keep dust to the outside with `.and(facing(...))`
or the outer object only. On glass, `crevices()` ignores what is behind it (a dial behind
the glass is not a crevice in the glass). Clear glass tints what is behind it by its
`opacity`: for window or clock glass keep it near 0.03 to 0.08. Masks, which follow the live shape (make the drum taller and the rust,
dust and mud move with it):
- `edges({ width?, amount?, chips?, chipSize?, seed? })`: edges, corners and rims, as `wear`.
  An edge rounded wider than `width` counts as smooth: for a big round-over (a radio's
  35 mm rounded top), set `width` to about its radius, or use `facing()` toward it.
- `crevices({ width?, amount?, seed? })`: creases, seams, inside corners and where other
  objects come close, as `dirt`.
- `facing(direction = [0, 1, 0], { angle? })`: surfaces facing a world direction (dust,
  snow, bird droppings, sun fading), full when facing it, gone by `angle` degrees off (default 60).
- `noise({ scale?, amount?, softness?, seed? })`: blotches `scale` meters across (default
  5 cm) covering `amount` of the surface (default 0.5, also with soft borders), borders from
  hard (`softness` 0) to a wide, low-contrast fade (1, default 0.5). Mostly to break other
  masks up.
- `height(from, to, { axis? })`: a fade from `from` (none) to `to` (full), in meters up in
  the world. Mud is full low down, so it goes from high to low: `height(0.3, 0)` is full
  at the ground and gone by 30 cm (mud, damp, a tide line); `height(1.5, 1.8)` is full
  from 1.8 m up (soot near a ceiling).
- `streaks({ width?, length?, amount?, softness?, direction?, seed?, from? })`: drips running
  down walls and slopes (rust bleeding from bolts, rain marks under a sill), each `width`
  across (default 1 cm), about `length` long (default 15 widths, at least 5 cm), thinner and
  fainter toward its end; `amount` how many (default 0.4). Tops get none. `from` (a mask)
  says where they start: each run starts at the top of where that mask shows and runs down
  from there. Rust from bolts: `streaks({ width: 0.006, length: 0.2, from: within(bolts,
  { fade: 0.005 }) })`; rain from a ledge: `from: height(1.21, 1.2)` (everything below
  1.2 m; the runs start at the line); from chips: `from: edges(...)`. Make the source at
  least a streak's width tall. Without `from` they start at random spots, and
  `.and(height(...))` only cuts them off.
- `within(shape, { fade? })`: inside a shape placed in the world (not part of the model),
  fading out over `fade` meters around it: one region, such as the bolt heads rust runs
  from, the spot a hand rests on, a patch of moss.
- `exposed({ width?, amount? })`: parts that stick out at the size `width` (default 3 cm):
  knobs, ridges, rims and the edges of raised letters, rounded edges up to about `width`
  round, the top of a head. Where hands rub and knocks land, also on smooth carved shapes
  where `edges()` finds nothing. It looks `width` along the surface each way: flat faces
  get none however thin the part or whatever it is joined to, hollows and grooves get none,
  an edge gets a band about `width` wide (`amount` sets how far in), rods thinner than
  about `width` get it all over.
- `everywhere()`: the whole surface (a layer with no mask shows everywhere too).
- Combine with `.and(...)` (both: strengths multiplied), `.or(...)` (either) and `.not()`:
  rust on some edges is `edges({ width: 0.02 }).and(noise({ amount: 0.4 }))`.

`render --layer rust` shows one layer's mask alone (white where it shows, dark blue where
not, gray on other materials; `wear` and `dirt` work too), and `inspect` lists each layer
with how much of its material's surface it covers. Layers go in the baked textures. See
`examples/oil-drum.ts`. For more wear in one spot (an arm rest, a step), paint that spot
with a copy of the material whose layers are heavier.
**Scene layers and lights:** `settings({ layers: [...], lights: [...] })` paint every
material in the scene at once, after each material's own layers, in renders and in the
baked textures (which turn on by themselves). `layers` are written like a material's (a
night tint over a whole room: `{ name: "night", color: "#5a4048", blend: "multiply" }`).
`lights` are lamps: `{ at: [x, y, z], color?, strength? (default 1), range? (meters,
default 2), name? }`. Each adds the surface's own paint color (before the scene's
layers, so a lamp still shows through a night tint) times its color and strength, most
on faces turned toward it, fading smoothly to nothing at `range`. A red lamp in a dark
cabin: `lights: [{ at: lampPos, color: "#ff4020", strength: 3, range: 2 }]`. They are
painted on, not real light: no shadows (a lamp lights through a wall too, on the faces
turned toward it), colors stop at full brightness, and a viewer's own lights
still shine on the model. `render --layer light1` shows where one reaches.
Layers belong to a material, so a decal or stripe painted in its own material stays
clean on a muddy frame. Give it the same layers (`material({ color: "#fff", layers:
frameLayers })`): masks are worked out in the world, so the mud runs across the border
unbroken.
Shiny metal shows what it reflects: a big flat panel of `metallic: 1` reflects one plain
patch of the room and can look dark or flat. Rougher (0.4 and up) reads as brushed steel;
a light steel look from a photo is often closer to metallic 0.5 to 0.7.
To paint only a rim or border, paint the whole face, then paint the inside back with
a smaller copy of its outline (`extrude(...)` of a slightly smaller `roundRect` or `curve`),
rather than shaping a thin ring by hand.
Each material becomes a glTF material,
and each object exports one primitive per material. Inner materials win. Across a smooth
join, colors blend but materials do not: each triangle takes the dominant side.

**Names:** `shape.name("hand_l")` labels a part. `inspect` lists every named part with its
world bounds, and errors show the path to the failing node.

**Reuse:** a shape value used in more than one place is written once in the IR (`defs`) and
referenced, so the IR stays small and the reuse is explicit. Within one object the engine
also works it out only once: the same shape at the same place, used again (as it is, in
another color or material, grown with `.round`, as a cut or a paint region), reuses the
first one's result. So raised panels made from the body itself (`body.round(0.002)
.intersect(band).material(trim)`) cost little more than the body.

**Objects** (separate parts in the exported file):
`object(name, shape?)`, `group(name, ...children)`, `.position()`, `.rotation()`, `.scale()`,
`.material(m | { name?, color, metallic, roughness, ... })`, `.add(...children)`, `.voxelSize(v)`,
`.tolerance(meters)`, `.maxTriangles(n)`, `.pieces(n)`, `.setInto(...names)`, `.layered()` (see Checking). Sibling objects need distinct names.
`voxelSize` and `tolerance` on a group apply to all its children, unless a child sets its own.
`voxelSize` is in world meters, after every scale: the object's `.scale()`, its groups',
and a `.scale()` on its shape. A shape made 1 unit tall and scaled up 4 times with
`voxelSize(0.02)` gets cells of 2 cm in the world, 200 across a 4 m tree (not 50): pick it
for the size the object ends up. `inspect` warns when a scaled object gets very many
cells (or very few). An object that sets no `voxelSize`, inside groups that set none,
starts from the scene's cells; automatic detail makes its shape finer, but not paint on
it: a small sign with painted text needs a `voxelSize` of its own (`inspect` says so).
`.material()` on a group (an object with no shape of its own) does too: each child without a
material of its own gets it, and so on through groups inside it (a child that has a shape keeps
its material for itself; its own children do not get it).
Walls thinner than about 1.5 voxels (a cup cut from a cylinder, a bent sheet, a sign or
a sheet of paper thinner than a voxel) come out ragged, with holes, or not at all, so
such an object is meshed again with cells of 2/5 of its walls. The walls are
found from the shape itself, so even ones the first mesh missed completely count. If a
thin part still breaks at the new cells (a lamp's shade, when the first cells came from
its pole), it gets one more round. Things smaller than about 3 cells (an apple in a
room) get a sixth of their size, and things that came out empty are tried again finer.
The finer cells are kept to about 4 million on the object's surface (a small cup can go
much finer than a room); `inspect` says what it did under `autoDetail`, with where the
thin walls are and which parts they are in. A narrow gap between two parts counts too
(plates stacked 5 mm apart make the whole object much finer): it is named as "a gap of
5 mm between parts "a" and "b"". It warns when the whole object got much finer for a few
thin bits (or says it went finer because the object is small: a gem), when a wall is too
thin even for that, or when an object still came out empty. A big object whose thin spots
cover under 3% of its surface, where finer cells all over would be over about 500,000 (a
2.6 cm gap at a ship's rudder made a 31 m hull 0.026 m cells: 327 s of work), keeps its own
cells instead: `inspect` warns "a thin spot ... would need cells of ..." with how thick it
is, its share of the surface and the box it is in, so it can be thickened, made its own
object, or given a `voxelSize`. Setting `voxelSize` on the object or a group around it turns
this off: then `inspect` warns about the thin walls instead.
On a big mesh (over 400,000 triangles before simplifying) the small cells are only kept
where they are needed: flat stretches get bigger cells again, merged from blocks of 2, 4 or
8 small cells a side (back to about the first cells after automatic detail; 2 a side
otherwise), like an octree. A block merges only when its surface is one sheet of one
material and color, turning less than 10°, and its changed triangles stay within a tenth
of a cell of the surface; thin walls, edges and borders keep their small cells. (A clockwork
owl body with a few thin parts: 3.7 million raw triangles became 1.4 million, and the build
went from 124 s to about 75 s.)
`pieces(n)` says the object is meant to be n separate pieces (a pair of eyes: 2), so
`inspect` warns only when the count is different. An object whose shape is a mirror
(`eye.mirror("x")`) with one piece on each side needs no `pieces`; nor does one with
text or a `drawing()` in it (lettering, a pierced carving): its pieces are expected.
Small bits that came apart only in the mesh, where a part is thinner than the grid (the
true shape still joins them to the rest), are not counted as pieces: off the point of a
tapering part (a cone's tip, a claw) they are meant and not mentioned; elsewhere one
line says where detail was lost.

**Scene:** `scene(...objects).settings({ voxelSize?, resolution?, tolerance?, textures?, ground?, layers?, lights? })`. Detail
defaults to 160 voxels across the largest side of the whole scene (a cloth counts as its
flat sheet where it starts, a rope as the straight line between its ends: so
`inspect --object` of one object does not wait for every cloth to fall). There is a floor at
y = 0 unless `ground: false` (a space station, a scene built round its middle at y = 0):
then `check` says nothing floats or lies below the ground, and `drop()`, `settle()`,
ropes and cloth have no floor to land on (a drop with nothing under it is an error).

**Textures:** `settings({ textures: true })` (on by itself when a material has a
`pattern`) bakes each object's surface into three
pictures in the .glb: color (JPEG, to keep files small), bumps (a normal map) and
metal/roughness (both PNG). Every pixel is read
from the exact shape, so painted lines, flowers, labels and gold rims stay sharp, small
dents and engraving show as bumps, and a painted gold line is shiny even on a porcelain
cup. The metal/roughness picture's red holds how open each spot is to the room's light
(glTF's occlusion picture): cracks, grooves, sunk letters and the gaps around bolt heads
darken as in `render --source field`, in three.js and Blender too. An object with a
sticker gets about 48 pixels across the sticker's smaller side, so its letters stay
sharp on a coarse part. The mesh then needs no edges along painted borders, so painted models get much
lighter (a tea set with gold rims: 44,000 triangles down to 26,000). Materials that
differ only in color, metal or roughness share the object's pictures (paint too thin to own any triangles is listed by
`inspect` under `paints`); glass and glowing materials stay separate. `true` sizes the pictures from the
object's surface area: about the same pixels per meter on every object (about 4096 pixels
across the scene's longest side), from 256 up to 1024, and never finer than two pixels per
voxel. So a small jar with a fine voxel size gets a small picture, not a 1024 one. Objects
with a sticker keep two pixels per voxel of their own, as letters need the pixels, and a material
pattern keeps about three pixels across its `scale` (fur on small hands, 3 cm wood grain on a
7 m hull), finer than two pixels per voxel if need be, but only up to 1024 pixels: past that
`inspect` warns, and `textureSize` sets more; `{ size: 2048 }` sets
it (64 to 8192) for every object in the scene, and `object(...).textureSize(2048)` for one
object (a dial with fine print; or 256 for small plain parts). Building gets slower (seconds per object)
and the file bigger (1 to 3 MB per object at 1024 with patterns; 2048 is four times that,
and big files load slowly in web viewers; a `.glb` over 20 MB gets a note naming the objects
that cost the most, split into mesh and pictures). A size too small for an object's many surface
patches (a chain at 256) is doubled until they fit, with a note. `inspect` gives each
textured object's `textureSize` and `texturePixel` (how big one picture pixel is on its surface) and warns
when a pattern is finer than 2 pixels or a sticker is under 24 pixels tall: they would
blur in the file, so set a bigger `textureSize` or give the painted part its own object.
When textures turned on by themselves (no `textures` setting), only objects with a
patterned or layered material (or a picture laid on them), objects with painted lines
thinner than two cells (a `drawing()` line as paint: staff lines, pinstripes) and objects
that ask for it are baked: plain objects keep plain material colors and no pictures. Set
`textures: true` to bake every object (fine paint on a plain material stays sharp).
`object(...).textures(true)` (or a `textureSize(n)`) bakes one object even when nothing
else in the scene does; `.textures(false)` keeps one plain under `textures: true`.
Painted borders cost many triangles when meshed (every painted line gets a row of tiny
triangles down each side); baked, the mesh needs none: two pages of sheet music drawn
as paint, 138,828 triangles meshed, 24 baked.

**Triangle count:** `tolerance` is how far simplification may move the surface, in meters.
It defaults to a quarter voxel; `0` keeps the full grid mesh. A larger tolerance also
allows more shading error, so bumpy shapes (foliage, noise) shrink a lot more with it. `maxTriangles` is a budget
(for example for a low LOD): simplification keeps going past the tolerance until the
object fits, or until removing more would break the surface (then `inspect` warns).
When the budget pulls the mesh well past the tolerance, `inspect` says how far (a row of
60 books held to 14,000 triangles: 2.6 cm off, dents and wedges on flat faces); the baked
pictures still read the true surface, but the dents stay in the mesh.
The defaults aim at the whole model in view: a small smooth object (a cup, a lens) seen
up close with `--object` can show soft dents in its shading. If it will be seen that
close, give it a smaller tolerance (a tenth of a voxel roughly doubles its triangles).
Round corners by a voxel or more, or not at all: a box rounded by a quarter to most of a
voxel keeps a thin strip of tiny triangles along every edge (a 1.2 m plank at 4 mm
voxels: 30 triangles sharp, about 8,000 with a 2 mm radius, under 1,000 with 4 mm).

**Export formats:** `build -o model.glb` (the default) writes glTF 2.0 binary, which holds
triangles only. Vertex data is packed small (`KHR_mesh_quantization`, a standard glTF extension that three.js,
Babylon.js and Blender read): normals and tangents as 8-bit numbers
(16-bit on mirror-like materials, roughness under 0.3, where 8 bits would leave faint rings
in reflections), texture coordinates and vertex colors as 16-bit (under a tenth of a pixel
even on an 8192-pixel picture), and triangle corners as 16-bit when a mesh has under
65535 points. Positions stay full floats. On the real-model test set this made files 27%
smaller (67 MB to 49 MB in all; the shop scene 24.9 MB to 17.2 MB) with no visible change.
`build -o model.obj` writes a Wavefront OBJ and a `model.mtl` next to it, for
editing in Blender: two triangles that make a near-square face join into one quad (flat
parts come out all quads, round ones partly), colors ride on the vertices, materials go in
the .mtl (baked pictures are not carried). Add `--quads` to remesh every object into quads
in rows that follow the shape: around a kettle's body, along a chair leg, rings on a lid
(a direction field, the "Instant Meshes" method). On the test models 94 to 98% of the
surface is quads and 82 to 92% of the points have four edges, the mesh is closed and
manifold wherever the built mesh is, rounded edges narrower than a quad get a row along
their middle, and quads get smaller where the surface bends tightly (to stay near the
tolerance). The quads are evenly sized, so there are usually more faces (1.4 to 3 times),
and it takes a few seconds longer. Objects whose triangles already pair into square
quads (a box, a crate) stay as they are. From code:
`buildObj(scene, "model.mtl", { quads: true })` in `codeto3d/node`.

**Previews:** `render --source field` (default) draws the exact shape from the math;
`mesh` draws the triangles that `build` exports, and `wireframe` adds their edges.
`weights` colors a rigged mesh by its skin weights, one color per bone, and draws the
bones. `glb` builds the .glb, reads it back and draws exactly what it holds: the
baked pictures (color, roughness, bumps) with their JPEG blur and seams, as a viewer
would show them. It is the quickest way to check textures, and `--object` and `--zoom`
work with it. When textures are on, `mesh` draws the file the same way (plain vertex
colors would smear a thin painted stripe across big triangles); only `wireframe`, or
`mesh` with `--bones`, draws the bare triangles. `render` also takes any `.glb` file
(made here or anywhere else) and draws it as it is (`--source glb` or `wireframe`);
`--object` and `--zoom` then take its node names or paths. Previews light the model like a small photo studio that turns with the camera:
metal and glass show reflections, `roughness` blurs them, a key light from the upper right
casts shadows, and colors go through the same neutral tone mapping (Khronos PBR Neutral)
that three.js and Blender offer, so a model looks about the same there.
`--bones` draws bones on any mesh preview (a stick per bone, a dot at its joint).
`--object name` (or a path like `car/wheel`) shows only that object and its children,
zoomed to fit, for checking small parts of a big scene; it meshes only what it shows, so
it is quick. `--part name` zooms to every
part with that name (set with `.name()` on a shape, like an eye inside a head) and still
draws what is around it (it builds the whole scene; add `--object` with the part's object
to make it quick); the weights view lists each bone's color under the picture.
`--zoom` (the same flag as `--part`) also takes an object name or path (zoomed to it,
with everything around it still drawn), `object#part`, a point and radius `x,y,z,r`, or
a box `x0,y0,z0,x1,y1,z1` (in meters, world coordinates: where things are in the whole
scene after groups, positions and placing, as `inspect` gives each object's `at`; the
picture is framed on what is drawn inside, not on empty corners): `render shop.ts --zoom counter#drawer` or
`--zoom 0.4,0.9,-1,0.15`. A scattered name (`apple`) frames all its copies, and with `--pose` an object (a hat on a
bone) is framed where the pose moved it, with its baked pictures (`--source glb` too). A zoom to a spot (`x,y,z,r` or a box) with the
mesh or glb source builds only the objects that reach near it (far ones are left out of
the picture); a zoom to a name builds the whole scene: add
`--object` with the group around the spot to make it quick (the shop: 46 s to 11 s). The camera steps back and narrows its lens, so the picture is
a crop of the same view, fitted to the corners of what is zoomed as they land in the picture
(a flat box seen at a slant fills it). When something in front covers the spot in a view
(a close-up of a wall behind a parked truck), render says so; `--clip` then leaves out
everything in front of the spot (a cut across the view just before it; what is cut away
casts no shadow either), with every source and with `--pose`: `render station.ts --zoom -4.5,1.9,-0.6,0.8 --clip`.
Strands (hair, fur, grass) are drawn in zoomed and clipped pictures too, and an object made
only of strands can be the zoom or the object: `render boy.ts --zoom hair`.

**Kept between commands:** each object's mesh and baked pictures, the measured `dropOnto`, `onSurface` and
sticker results, and the placed scene (`place` steps, scatter, ropes and straps) are kept
on disk, so the next `render`, `inspect` or `build` of an unchanged object loads it
instead of making it again: change one object, or a material only some objects use, and
only those are made again. With textures on, an object's mesh does not read its
colors, patterns, wear, layers or paint that only colors (they go into the pictures), so
changing those (a layer's opacity or mask width, say) bakes only its pictures again and
keeps its mesh. A material's own `opacity` and glow do change the mesh. An object's pictures
are baked again only when its own surface, materials or picture size change, or (when it
has dirt or `crevices()`) the shape of a neighbor close enough to its surface to darken
it: a sticker or a new color on a neighbor bakes nothing again next to it. Close enough
goes by the neighbor's surface, not its box. Pictures that follow the world (wear, dirt,
layers) also darken where neighbors come within a twentieth of the scene's size (its
diagonal), the reach of ambient occlusion: on a 25 m airship that is 1.27 m, so cargo
moved on the gondola deck bakes the balloon above it again. Objects are
baked at the same time, on all cores (a space station's 55 baked objects: 23.5 s to 5.5 s).
The .glb file is kept
too: `build` of an unchanged scene, or `render --source glb` of it (posed or not),
loads it, and `build` leaves a file that already holds it as it is. Placing is kept step by step too: each object's `place`
steps, each scatter and each rope on its own, keyed by what it moves (its own shape,
settings, steps and where it starts) and checked against only what it could touch
(what it names, and every shape near where it was tried). So an edit far from them (a
sticker on a body across the scene) loads the 72 scattered rocks in seconds instead of
minutes, and the result is the same as working it out again; an edit near them, or to
what they rest on, works out just those again (and what comes after them, from where
they now are). A rope is kept by what it felt: the field in the small cells of space it
asked about while hanging (the shape narrowed to each cell). So an edit to the object it
hangs from, away from the rope (a ship's stern windows, with 18 ropes on the hull and
masts), keeps it: 8.5 s to 1.4 s for the first `render` after such an edit; an edit where
it hangs or rests works it out again. Straps are kept the same way (keyed by what they wrap). In a scene with
cloth all of these are kept too: a cloth is kept on its own, and what is placed,
scattered or hung on or near it is keyed by where its sheet lies (`build`, then
`render --object bottle_1` of the same scene: nothing placed again). The scene's cell
size (worked out from the whole scene's box) is kept the same way. `check` keeps each
pair it measured under both objects' own shapes (and each object's box), so checking
again measures only the pairs where something changed (343 objects: 13 s, then 2 s;
2 s after moving one object). A new engine build starts fresh. They
live in the temp folder (`codeto3d-objects`, at most 8 GB; the longest unused go first).
`CODETO3D_NO_CACHE=1` turns this off; `CODETO3D_TIMES=1` prints how long each step and
object takes: each part of placing (first checks, place steps, scatter, ropes, straps and
cloth, and what waits for a cloth) with each placed object, each scatter pattern and
each cloth (its seconds and main steps) on its own line (for `check`: each slow pair as it is done, and what in it took the time). Each object's line (and each of its steps) shows its own work first, summed over threads; the wall time after it also counts the time it waited while other objects were made. Stopping a command (a time limit, Ctrl+C) also stops the engine.
`--views` takes any of `front`,
`back`, `left`, `right`, `top`, `bottom`, `iso`, or any angle as `yaw:pitch` or
`yaw:pitch:fov` in degrees: yaw turns around the model from the front (`90:0` is the
right side, `-30:0` a bit to the left), pitch raises the camera (`0:90` looks straight
down), fov is the lens angle (default 35; `0` means no perspective, like the named views).
The model is always fitted to the picture, so a narrow lens flattens the perspective but
does not zoom in: for a close look at fine print, render that object alone (`--object`)
or a named part (`--part`).

**Building from a picture:** `codeto3d compare model.ts photo.jpg --view auto` finds the
object in the picture (by its plain background, or a PNG's transparency), draws the model
from the picture's angle, lines the two outlines up, and writes
`model.photo.compare.png` (one file per picture): PICTURE | MODEL | DIFFERENCE | LOOK
(DIFFERENCE: blue only in the picture, red only in the model; LOOK: gray where the colors
match, yellow to red where they do not). It prints the view it used, the outline match
(shared area over combined area) and notes like "the model is 12% wider for its height",
"top left: the model has parts where the picture shows none", "the model's bulk sits 6% of
the width further right" (a part in the wrong place) or "much of the difference is in thin
parts" (rods, bars and cables a few pixels off cost a lot; the note gives the match
without them). The outlines are lined up either by their boxes (same center, the longer
side the same length) or by their solid area (same amount, same center of mass),
whichever fits better, so one long cable cannot rescale everything. The loop:
1. Find the picture's angle. `--view auto` searches all around, from level to well above,
   with different lenses, and prints the best few (5 to 40 seconds); colors tell the front
   from the back, but check that the angle it found makes sense. Or give it yourself:
   `front`, `back:20` (a side and a pitch), `30:15` (yaw:pitch; yaw 90 is the right side,
   negative yaws are fine: `-30:15`), `30:15:20` (with a lens angle: 0 for a flat look,
   about 20 for a product photo, 35 default, 50 for a close phone photo). The lens matters
   as much as the angle: the same model can read "11% wider" with one lens and "12%
   narrower" with another. `--view a,b,c` scores each and draws the best. The right angle
   with the right model scores 95% or more.
2. Get the proportions right first (the "wider/narrower" note), then the big parts, then
   details. A detail smaller than a few pixels of the picture does not move the score. To
   measure the object in the picture (its width at each height), look at the PICTURE panel.
3. Re-run after each change with the view you found (auto again only if a big change may
   have moved it). Above about 90% the outline is close. Glowing parts are fine: their
   halo is not counted.
4. Then the look. Where both have the object, `compare` splits the picture's object into
   its color areas ("the dark brown part") and checks each on the model: the **look
   match** (colors and fine detail, 1 = the same) and notes like "the blue part (middle,
   91% of the object, picture #2f5ca2 model #aa2627): the model is another hue (closer to
   red)" or "smoother: the picture has 4.5x the fine detail here (grain, speckles,
   scratches, small parts)". The colors are given as #rrggbb: start from the picture's.
   A photo's light is not the preview's, so the overall lightness is evened out first
   (a note says so when it is far off); a part that is lighter or darker than the rest of
   the object still shows. "Busier" means the model has more fine detail than the
   picture (wear or a pattern too strong or too small). Fine detail is measured at a few
   pixels, so thin streaks over a big area count for little: look at the LOOK panel.
   In JavaScript, `comparePng` also returns `regions`, one per color area, with the
   numbers behind each note.
- The picture should show one object on a plain background (or be a PNG with a
  transparent background). A shadow on the floor counts as part of the object: crop it
  out or ignore that note. A busy background makes the score meaningless (`compare` says so).
- One picture only shows one side. Check the others with `render` and keep them believable;
  compare each extra picture you have (each gets its own output file). Two pictures can
  disagree a little (a part 55° around in one and 90° in the other): fit both about equally.
- `--size` is the panel width (default 512); `--source mesh` compares the exported mesh;
  `--object` compares one object of a scene; `-o` names the output.

`inspect --summary` prints a short text report instead of the JSON: one line per object
(triangles, size, position, materials, pieces) and its warnings. Groups with no surface of
their own and nothing to report are left out. The same kind of warning on several
objects (thin bevels on most parts of a machine, a pattern too fine on every pipe) is
said once at the end, naming them all; the JSON lists it under `repeated` (`says`,
`objects`, and `items`: which of the objects' own warnings it stands for), and each
object keeps its own warnings too.

**Inspect:** per object, sizes, triangles, materials, named parts with bounds, and
warnings. `pieces` counts solid pieces that do not touch, and `pieceList` says where each
one is and which named part it sits in; `hollowSpaces` counts closed surfaces sealed
inside the solid (hidden cavities that only cost triangles).

**Size and symmetry checks:** `inspect` warns when an object named like an everyday
thing (by the last word of its name: "dining_chair_2" is a chair, "chair_leg" is a
leg) is a strange size, such as a chair 90 m long (centimeters typed as meters) or a
cup the size of a bucket. Ranges are wide; it is for clear mistakes. The size is
measured along the object's own axes (a sword lying at a slant is as long as one
standing), with its children but without what it holds (children attached to a bone,
or named as another thing: a person's spear). A name of more words ("car_door",
"street_lamp", "bird_house") is often a part or a small kind, so it only warns about
centimeters or millimeters typed as meters. `realSize` shows what it took the thing
for. It also compares left/right pairs by name (`ear_l`/`ear_r`, `eye.L`/`eye.R`,
`armLeft`/`armRight`, `left_ear`/`right_ear`, mixed styles, and numbered ones like
`hand.L.001`/`hand.R.001`), both named parts in a shape (rigged ones too, at rest)
and sibling objects: "ear_l is 3 mm higher than ear_r", or "ear_l and ear_r are both
on the same side of the middle" (a copy not mirrored). Only pairs about the same size
(within 10%) are compared: two trees of different sizes on uneven ground are no mistake.
With `inspect --object`, a group around the asked object holds only that one, so its
size is not judged. The middle is x = 0, the
middle of the object, or where the pairs agree, whichever fits them best (a model
built around x = 1, holding a sword on one side, is fine). For the whole mesh it
reports `symmetry: { middle, same, sticksOutAt }` (how much of the surface matches
its mirror image, and where one side sticks out); that is not a warning, as a
handle or a cap on one side is usually meant. Two parts turned the same way (both
ears tilted right) only show up there.

**Rigging (spike, see `docs/rigging-spike.md`):** `skeleton(bone(name, { head, tail,
parts? }, ...childBones))` on an object with `.skeleton(rig)`. A bone rotates around its
head and moves the named parts in `parts`; skin weights come from the shape tree, shared
across smooth joins. `rig.pose(name, { bone: { rotate, translate } })` adds a named pose
(degrees, relative to rest, around the bone's axes); `render --pose name` shows it
(drawn from the bent mesh, with its baked pictures when textures are on, as the posed file looks).
Rotations add up down a chain: turning `upper_arm` 40° and `forearm` 30° bends the hand
70° from rest, so give each bone only its own bend. For a bone that points down (a leg,
model facing +Z), a positive X rotation swings its end backward: a knee bends with
positive X, and lifting a thigh forward is negative X. A bone pointing back (a tail,
-Z) lifts with positive X; one pointing forward (a trunk, +Z) lifts with negative X. For a bone pointing any other way,
`{ axis: [x, y, z], angle }` turns it `angle` degrees around that direction (right-hand
rule) instead of `rotate`: a tentacle pointing out along [1, 0, 1] curls up around
[1, 0, -1]. `twist: degrees` turns a bone around its own length (head to tail) before
its `rotate`: `{ wing_l: { rotate: [0, 0, -40], twist: 30 } }` lowers the wing and turns
its skin to face forward, with no need to work out one combined turn.
Reaching: `{ forearm: { reach: [x, y, z] } }` turns the forearm and the bone above it
so the forearm's tail (the wrist) lands on that point (object space); `chain: 3`
bends three bones, `pole: [x, y, z]` is a point the elbow or knee bends toward.
`reach: "rest"` keeps the tail where it is at rest: with `hips: { translate: [0,
-0.3, 0] }` and `shin_l: { reach: "rest" }` the hips go down and the foot stays on
the floor, the knee bending; the bones below it (the foot) also keep their rest turn
(plus their own `rotate`), so a tilting body does not tip the foot into the floor.
Without a pole an elbow or knee keeps the side it bends to at rest (a knee bent a
little forward stays forward however the foot moves), so give limbs a slight bend at
rest. A straight chain bends toward the front (+Z) unless there is a pole (inspect
notes it); a point out of reach stretches the chain toward it (inspect notes how far
short). Reaches that share bones (both arms with `chain: 3` through the spine) are
solved together; if they still pull against each other, inspect names them. `inspect` also warns when a pose pushes a limb
through the body: the posed mesh cutting through itself between bones that are not
joined (a hand in the chest, one thigh through the other), leaving out what already
crosses at rest.
`childObject.attach(bone)` makes a child object follow a bone rigidly. Exports as a
glTF skin. Example: `examples/rigged.ts`.
Bone axes: by default pose rotations use the object's axes. `skeleton(...).orient("bone")`
(or `orient: "bone"` on one bone) turns each bone so its Y axis points from head to tail,
as in Blender, and rotations use the bone's own axes; `roll` twists the bone around its
length. `inspect` lists every bone's axes. `build --pose name` exports every skeleton
frozen in a pose (deformed meshes, attached objects moved, no skins).
Weight control: `blend` (on the skeleton or one bone) sets how far a bone reaches and how
softly it hands over to the next; `strength` on a bone sets how hard it pulls where it
overlaps others (moves a crease; too strong, and posed the limb pushes into the body or
drags the body's skin along, so check a posed render); `skeleton(...).smooth(rounds)` blurs the weights along
the mesh. Clothes: `childObject.followSkin()` bends a child with its parent's skeleton
(weights copied from the body under it), sharing the parent's glTF skin.
Parts decide weights by where they are, not by what you meant: if the shoulder part
pokes out through the chest, the chest surface there belongs to the shoulder too and is
dragged when the arm moves. Keep each bone's parts inside the body region it should
move, and check with `render --source weights` (each bone's color is listed under it).
Bones' parts joined with `smoothUnion(k, ...)` need a skeleton `blend` at least as big
as `k`, or the blended surface between them belongs to no bone.
Surface outside every bone's parts (a skirt, a tabard hanging off the body) is weighted by
distance to the bones; `inspect` counts it (`outsideParts`, under `skeleton` or
`followSkin`) and warns only where its weights jump from one bone to another between
neighboring points, faster than the bones' `blend` hands over (the mesh tears there
when posed).
Machines (a desk lamp, a robot arm) want stiff parts: a small `blend` on the skeleton
(`skeleton(...).blend(0.005)`) keeps rods from bending near the hinges, and putting the
hinge pin in the part that turns keeps each piece in one bone.
Long chains (tentacles, tails, necks) want the opposite: `skeleton(...).chainBlend(0.5)`
makes each joint between a bone and its child hand over along at least half of the
shorter bone's length, so a 7-bone tentacle bent at every joint curls instead of
folding in sharp corners (each bone's `blend` is raised to that, never lowered).

Parts between two bones (pistons, struts): `child.attach("thigh", { pivot, aim: ["shin",
point] })` rides on the thigh and turns around `pivot` to keep pointing at `point`, a
spot that moves with the shin (all points in the parent's space, at rest). Model it at
rest, pointing from `pivot` at `point`; it keeps its length. `piston(name, { from:
["thigh", a], to: ["shin", b], radius })` makes both halves of a hydraulic piston that
way (a cylinder on one bone, a rod on the other sliding in and out of it; by default
it holds together while the ends are 0.5 to 1.05 times their rest distance apart, as a
bending joint mostly pulls them closer; `body` and `rod` set the two lengths):
`object("mech", frame).skeleton(rig).add(...piston("knee_piston", { ... }))`. Posed renders and `build --pose` turn them; a
rigged .glb carries only the bone each rides on (glTF has no aim).

**Clips (animations):** `rig.clip(name, [[seconds, pose], ...], { loop?, ease? })` makes
a named animation of the skeleton's poses (`"rest"` is the rest pose; add the poses first;
times go up). It exports as a glTF animation keying every bone's rotation and translation,
so a player plays it by name: `rig.clip("walk", [[0, "contact_l"], [0.25, "pass_l"],
[0.5, "contact_r"], [0.75, "pass_r"], [1, "contact_l"]], { loop: true })`. Poses with
reaches are solved first, as for previews. `ease: "smooth"` (default) samples 30 times a
second along a curve through the keys (it doesn't stop at each key, and doesn't overshoot
much); `"linear"` writes the keys alone, straight between them. `loop: true` makes the
curve run on through the seam (give the last key the first key's pose). Attached objects
ride their bones; `build --pose` (frozen) writes no clips.

A scene meant to be seen in a pose: `scene(...).pose("kneel")`. Placing (`onTop`,
`drop`, ...), scatter, ropes, straps, cloth and `check` then see every skinned object
kneeling, and `render`, `build` and `view` show that pose by default (`--pose rest` shows
the rest pose, `--pose other` another). Model at rest as usual: no need to work out
where the pose puts things. For placing, ropes and check a skinned object is posed as
pieces: each bone's parts (and each piece of what no bone is bound to, given to the
nearest bone), cut in slices along the bone, each slice moved by the skin weights on its
surface (as the posed mesh moves there, near enough), joined as smoothly as at rest. `check --pose name`
checks another pose (check says which pose it used). A rope inside a skinned object
gives its ends at rest: an end on the body (or on an object attached to one of its
bones) goes where the pose takes it, an end away from it stays (on a post, a deck),
and the rope hangs between them in the posed scene; `fromBone` / `toBone` name the bone
an end moves with when it is in the air near the body. Without a scene pose, a rope
that `attach`es to a bone moves stiffly with it in every pose, and placing warns for
each pose where that pulls an end away from what it hangs from. A rope outside the
skinned object (reins from a horse's head to the saddle) works the same way: an end on
a posed body follows it, and without a scene pose placing warns when a pose would pull
that end away. A strap on a bone (`attach`) is wrapped around the body at rest and rides
on its bone in every pose, as the skin under it does. One part name listed on several
bones (all four hooves as one "hooves" part on the four pastern bones) is split between
them by distance: each hoof goes with the nearest of those bones.

**Checking where things are:** `codeto3d check scene.ts` measures every pair of objects
that come close and prints what overlaps (where, and the shortest move that pulls them
apart, naming the smaller one to move), what almost touches (likely meant to touch),
what floats, what is buried under the ground, and which pairs touch:

```
19 objects, 27 pairs close enough to check (closer than 1 mm counts as touching): 3 overlap, 12 touch, 4 almost touch, 3 float
overlaps:
- table and cup2 overlap around [0.350, 0.765, 0.200] (a region 8 cm x 1 cm x 8 cm); the shortest way apart: move cup2 up 1 cm (or table the other way)
floating:
- lamp touches nothing: it floats 64.4 cm above plate2 (drop it 64.4 cm to rest on it)
- knob touches nothing: it floats 58.8 cm above floor; the shortest fix: move it toward -Z (back) 6 mm to touch jamb, the nearest thing held up (or drop it 58.8 cm to rest on floor)
- vase (with vase/flower touching it) touches nothing else: it floats 5 mm above table (drop it 5 mm to rest on it)
touching: room/floor + room/wall, room/rug + table, table + plate1, ...
```

The numbers come from the exact shapes, not the triangles, and they are guaranteed: a
gap is measured from both sides (a lower bound no closer pair of points can beat, and an
upper bound from two real surface points) and given as one number when the two agree,
or as a range. Shapes whose field is not an exact distance (smooth joins, bends, twists,
noise) are bounded by how much their field can be off, and the answer says "estimate".
"Floating" means a group of things that touch each other but nothing that reaches the
ground (y = 0): a table hanging in the air with cups on it floats as one. A scene with
`settings({ ground: false })` has no ground, so nothing floats or is buried. A near miss
is left out when something else already joins the two (a table and the floor, both on
a rug). Closer than `--tolerance` counts as touching (default half a voxel, at most
1 mm); `--near` sets the biggest gap called a near miss (default a sixth of the smaller
object, at most 10 cm); `--json` prints everything as JSON; `--only floating` (or
`near`, `overlaps`, `below`, `problems` for those four, a comma list) prints only those
parts after the counts. The real problems come first: what floats, what is below the
ground, near misses, then overlaps that may be mistakes (at most 12 lines in the summary;
all with `--only overlaps`). Overlaps that look built in (one goes all the way into or
through the other across the overlap's thin side, a frame's beam through a wall, a
spindle through a pinion; or a hoop round a tub) come after them, short, with the
`setInto` call that marks them meant (`--only builtin`; in `--json` they are in
`overlaps` with `builtIn: true`); their ways apart are not worked out, which saves time.
An object that overlaps many others is one short line: a few of
them, a count, and the one `setInto` call that marks them all as meant (all of them in
`--json`, `setIntoCalls`); lines alike but for a copy's number (`king_1` ... `king_28`)
are said once, as `king_*`. A child that overlaps its
own parent (eyes in a head) is listed apart, as it is often on purpose; so is an object
set into another on purpose with `object("fret", ...).setInto("fretboard")` (a gauge sunk
into a panel, feet pressed into a base), so the overlaps that are mistakes stand out.
A name in `setInto` covers that object and everything in it (`"deck"` and `"deck/*"` are the
same); a name that matches no object is an error, as for `onTop`; a plain name means the
nearest object of that name (a sibling in the same group first, then the group's
siblings and so on up: each jar's content into its own glass), and `setInto` on a group
covers everything in the group; `setInto("*")` means into anything (corals sunk into
rock and sand). `object("armor", ...plates).layered()` lets the objects in a group
overlap each other (layered armor, shingles); their overlaps with anything outside the
group are still checked. Overlaps on purpose are listed without ways apart. Three more
count as meant without a `setInto`: an object placed with `onTop` or `against` and a
negative `gap` (into its target), scattered copies sunk by a negative `gap` (into
what they are scattered on and into each other, as far as the gap says), and a rope's
end inside what it hangs from (the deepest point of the overlap within a few of the
rope's thicknesses of an end). When one object overlaps three or more others (a wall
with beams, a door and a dial set into it; a frame with axles through it), they are
said in one line with the one call that marks them all as meant, such as
`.setInto("roof", "door", "dial/plate")` on the wall (`setInto` works either way
round). Something that touches nothing but is at most 5 mm (and a 25th of its own size) from something held up (a
weight a hair under its rope, a cobweb 1 mm off a wall) counts as held, not floating;
it is listed under "a hair from what holds it up" (JSON `nearlyHeld`), and its near
miss still shows. A rope or a pinned cloth (fixed at its ends or pins) up to 2 cm from
something held up hangs from it: held, and not listed there.
Something held inside another without touching it (a liquid a hair inside its glass,
sand in an hourglass) is not floating and not a near miss: when it lies wholly within
the other's box and, moved down or sideways (along X or Z, either way), would meet it
within the near-miss distance, it counts as resting there and is listed under "held inside another" (JSON
`inside`). A pair set into each other by name (the object's own `setInto`, not a
group's or `"*"`) that ends up just apart counts the same way.

`codeto3d query scene.ts` answers single questions, one of each kind per command (more
with `--q`): `--between a,b` (apart, touching, or overlapping, with the gap or the ways
apart), `--ray 0,2,0:0,-1,0` (start:direction; what it hits first, where, and which way
that surface faces; `--only a,b` limits it), `--closest name --point x,y,z` (the nearest
surface point, or how deep inside the point is), `--slide name --onto other [--dir
0,-1,0]` (how far `name` can move before it touches: drop a box onto a table). Names are
object names or paths (`car/wheel`), a group's name (all its objects), `name/*` (an
object with all its children), or named parts (`table#top`, set with `.name()`;
`table#leg` means all parts named leg, `table#leg[0]` the first). `--q` takes the
questions as JSON, as `query()` does. From code:

```ts
import { check, query } from "codeto3d/node";
const report = check(scene);            // report.overlaps, .floating, .summary ...
const a = query(scene, { slide: { move: "crate", onto: "table" } });
a.distance; // 0.11: lower the crate 11 cm and it sits on the table
```

**Placing things by what they touch:** instead of working out heights by hand, say
where an object goes and the engine finds the exact spot when it reads the scene:

```ts
object("cup", cup).position(0.3, 0, 0.1).onTop("table")           // rests on the table
object("jar", jar).position(0, 0, 0).onTop("shelf#low", { gap: 0.002 }) // on one board
object("cabinet", c).position(-1, 0, 2).onTop("floor").against("wall", [-1, 0, 0])
object("plant", p).position(-3.9, 0, 3).drop().apart("wall")        // fall, then out of the wall
object("crate", box(0.4)).position(0, 3, 0).drop()                  // onto whatever is below
```

`onTop(target)` comes straight down onto the target (lifted above it first if it starts
lower), so set x and z with `position` first; `against(target, dir)` slides along `dir`
until it touches (backing out if it starts inside); `apart(targets)` moves out of
whatever it overlaps, the shortest way (or along `dir`); `drop()` falls onto the first
thing below, or the ground. Each takes a `gap` (for `onTop` and `against` it may be
below 0: sunk in that far, a crown pressed into coins; `check` then counts that overlap as
meant). A plain target name means the nearest object of that name, as in `setInto`: a
sibling in the same group first, then the group's siblings, and so on up (each table's
lamp onto its own table); a name found only further away must be unique, or written as
a path. The target is that object's own shape, not its children (a crate `onTop("hull")`
lands on the hull, not on a cabin or mast inside it); `"hull/*"` is the hull with
everything in it, and a group's name (no shape of its own) is always all of it. When parts hang lower than what
should sit (a saddle's stirrups and bags reach the blanket first, and it stopped 32 cm
up), `onTop(target, { by })` says what rests: `"self"` (the object's own shape, not its
children), a child (`"stirrups"`, or a path below it) or a named part (`"#seat"`); the
whole object moves: `object("saddle", s).onTop("saddle_blanket", { by: "self" })`.
Steps run in order, children move
along, and objects are placed after what they rest on, so a cup can go on a tray that
goes on a table, in any order in the file; things dropped onto each other stack from
the bottom up. Mistakes are errors that say what is wrong ("nothing of table is under
cup"). Mistakes that are quick to find come before any slow work (placing, ropes, cloth,
meshing): a name in `onTop`, `against`, `apart`, `scatter({ on })` or `strap({ around })`
that is no object or part, and the shapes of things that wait for a cloth (an outline
crossing itself, a bad cloth setting). `inspect` lists where each placed object went, and warns when one ended
up buried in another object ("buried: placing put it where chimney covers it": a jug
onTop a mantel shelf whose stones cover it). Only the position changes.
Placing looks only at shapes, never at paint, so a painted pattern does not slow it down.
Onto bumpy shapes (`displace`, smooth joins: fields that are not exact distances) a thing
comes down along a grid of rays across its underside, about two tolerances apart, and
the spot where it stops is then checked for overlap and backed out of; the exact search
over every point of the way stays for exact shapes and for `check` and `query`. It rests
within a fraction of a millimeter of where the exact search puts it, many times quicker
(a pebble scattered onto a heap of 45 bumpy stones: 7.7 s to 0.7 s; onTop a bumpy rock:
0.7–1.2 s to 0.1–0.5 s per object).

**Settling:** `settle()` lets an object fall and tip over until it rests steadily, the
way a real thing would: a box dropped on its corner ends up on a face, a plank leans on
a wall, things pile up on each other.

```ts
object("crate", box(0.3, 0.2, 0.2)).position(0, 1, 0).rotation(30, 20, 40).settle()
object("plank", box(0.04, 1, 0.2)).position(0.3, 0.6, 0).rotation(0, 0, 25).settle()
```

There is no physics run: each time it comes to rest it checks whether its middle is
over what holds it up; if not, it tips a little around the nearest contact and falls
again. Something balanced on an edge or a point gets a small nudge, so a cube on its
edge, a cone on its tip or a can on its rim falls over, and a bowl rocks upright. It
turns the object, so it is the last step. Things settle lowest first (things still to
fall hold nothing up), and the same scene always settles the same way. It does not
slide or bounce, and a ball on a slope rolls only so far (the note says when it was
still tipping).

**Scattering copies:** one object becomes a pattern for many copies spread at random,
each resting on a surface and none overlapping anything:

```ts
object("pebble", ellipsoid(0.05, 0.025, 0.035)).scatter({ count: 25, on: "table", gap: 0.01 })
object("stone", stone).scatter({ count: 40, area: [-2, -2, 2, 2], seed: 7 }) // on the ground
```

The copies are named `pebble_1`, `pebble_2`, ... and replace the pattern. Each is
turned a random amount around up (`turn: false` to keep them straight) and rests with
its middle over the surface, `gap` clear of the others and of everything around (a
negative `gap` instead sinks each copy that far into what it rests on, as `onTop`'s
does: stones half buried in a hill; `check` counts those overlaps as meant). `on` is an object, a group, a part ("table#top") or an
earlier scattered object (`on: "shot"`: all its copies);
`area` ([x0, z0, x1, z1], world x and z) limits where. The same `seed` always gives the
same copies. Spots are tried until 400 in a row find no room, so a smaller `count` never
finds room for fewer. When not all fit it is an error; `fill: true` places as many as
fit. Either way it says why spots were turned down, most often first ("tried 388
spots: 301 in bench, 60 hanging off an edge or too steep, 27 nothing of road under
the spot"). A scatter that takes long says how far it has got, and why spots fail,
every 10 seconds. Onto a cloth the copies are measured on a grid of spots across
them, as `onTop` a cloth is.
Copies are made after all other placing, so they land on the placed scene; copies on
something that stands on a cloth (a fruit bowl on the tablecloth) are made after that
is placed.

**Ropes, chains and straps:** an object with no shape can be made a rope that hangs
between two points, or a band wrapped around something. Both are worked out after
all other placing, so they hang over and wrap the placed scene.

```ts
object("cable").rope({ from: [-0.3, 0.78, 0], to: [-0.3, 0, 0.5], length: 1.2, radius: 0.008 })
object("chain").rope({ from: [0.8, 1.03, 0], to: [1.6, 1.03, 0], length: 1, radius: 0.004, links: 0.05 })
object("stay").rope({ from: [0, 2, 0], to: [1, 0, 0], slack: 1.05, radius: 0.006 })  // 5% longer than the gap
object("hoop").strap({ around: "barrel", at: [-1.2, 0.65, 0], width: 0.04, thickness: 0.006 })
```

A rope sags under its weight like a real one and lies over what is below it: a cable
from a table top to the floor goes over the table's edge and rests on the floor, a
long one lies on the floor without passing through itself, and a rope never goes
through what it hangs from (a ceiling). `length` must be at least the distance
between the ends; longer sags more. `from` and `to` are world points (where the ends are in
the scene), even for a rope inside a moved or turned group: unlike shapes and positions,
which are in the parent's frame, rope ends are not moved with the group. (Ends name
places in the scene the rope hangs between, often on other objects; world points keep them
there whatever group the rope is filed under.) When both ends are at or above y = 0 the ground is
solid too (unless the scene says `ground: false`). A rope's round end sinks into what it hangs from (it is attached there);
`check` lists that small overlap as meant ("where the rope ends"). An end set inside
something (on top of a post, in a hook) comes out of it on its way, never through it:
the bit of rope next to that end may move out but not deeper (a wire ending on top of
a coil's post goes over the coil, not down through it). `links` makes a chain of oval links that long
(at least 9 times `radius`, the wire's, so each hooks through the next), each turned a
quarter to the one before; the chain is a whole number of links from end to end, so
its length is the nearest that fits, and links that hang free of each other are not a
"separate pieces" warning. A rope inside a group that is turned and stretched unevenly
is an error (put it in a group scaled the same every way). A strap goes round `around` (an object, or a part
like "barrel#body") in the plane through `at` facing `normal` (default up), tight like
a rubber band (no dents), `gap` away. Across its `width` it is made of thin rings
(about 1.5 cm each), each fit to its own slice, so a girth on a body that gets wider
or narrower under it follows the body: it does not cut in at one edge or stand off at
the other. Placing warns when the loop is not likely the one
meant: when a plane through it facing another way would make a far shorter loop (a
`normal` given in the world for a strap on a turned head), or when around a whole object
the plane cuts across several of its parts and the loop is far longer than around the
biggest one alone (then wrap one part: `around: "horse#head"`). A rope or strap thinner than the scene's
voxelSize gets a finer one of its own. A strap round something that stands on a cloth
(a jar on the tablecloth) is made after that is placed. `inspect` (under `placed`) says how far each rope
sags and where it rests, and warns if some of it ended inside something (naming what).

Things can hang along a rope once it hangs: `.onRope(rope, at, { gap? })` puts the top
middle of an object's box on the rope's underside `at` of the way along it (0 at its
`from` end, 1 at its `to` end, by length), `gap` lower (a hook's or string's length), so
it follows the sag; no hand-drawn curve. `alongRope(rope, count, make, { gap?, from?,
to? })` makes `count` objects (`make(i, at)`) hung evenly along it, none at the very
ends (`examples/drying-line.ts`):

```ts
object("line_1").rope({ from: [-1.55, 1.85, 0], to: [1.55, 1.85, 0], slack: 1.04, radius: 0.004 })
...alongRope("line_1", 9, (i) => object(`fish_${i}`, fish.rotate(0, i * 25, 0)))
object("bell", bell).onRope("line_1", 0.5, { gap: 0.05 })
```

**Cloth:** an object with no shape can be made a sheet of cloth (a tablecloth, a towel,
a blanket, a curtain). It starts flat, `size` [width along x, depth along z] with its
middle at `at` (a world point), and falls onto the scene, worked out after all other
placing (and after earlier ropes and cloths, so a later cloth lies on an earlier one).

```ts
object("tablecloth").cloth({ size: [1.6, 1.2], at: [0, 0.9, 0] })
object("towel").cloth({ size: [0.5, 0.9], at: [0, 1.3, 0], turn: 90, friction: 0.6 })
object("curtain").cloth({ size: [1.2, 2.2], at: [0, 2.3, 1.1], pin: "back" })
```

It lies over what is under it and hangs down its sides in folds, catches on thin rails
and poles, does not go through itself, and grips what it lies on with `friction`
(default 0.4; 0 slides off like silk). `turn` turns the flat sheet around the up axis
first. `pin: "back"` holds its back edge (its -z side before turning; `"front"` +z,
`"left"` -x, `"right"` +x) where it starts: start a curtain flat at the rod's height
and it swings down and hangs straight (the held edge, and the rows after it, may sit
inside the rod or touch it: the sheet moves out of it along itself, toward its own
middle, and hangs touching it; up to 15 cm deep, more is a wall or beam it was put in,
and an error);
`"corners"` holds only the two back corners. `pinWidth` holds only that much of the
pinned edge's middle (a strap or a hook, not a whole rod); `pinPoints: [[x, y, z],
...]` holds the sheet's point nearest each world point (one hook, or a strap's two
ends; with or without `pin`). Each held point is moved onto its world point at the
start, so pins closer together than the sheet is wide pull the held points together
and the sheet gathers between them (a coat on a hanger narrower than the coat). `hang: true` starts the flat sheet hanging straight
down from `at`, which is then the middle of its top edge (its back edge before
turning), instead of lying flat: pinned, it hangs flat at once (an apron on a wall
hook, a banner) where a flat start would swing down and fold. A hanging sheet held by
`pinPoints` or `pinWidth` also starts with a tiny ripple (a few mm, more toward the
bottom) so it can buckle and fold instead of staying a perfectly flat card:

```ts
object("apron").cloth({ size: [0.5, 0.95], at: [0, 1.75, -0.97], hang: true, pin: "back", pinWidth: 0.3 })
object("towel").cloth({ size: [0.4, 0.7], at: [1, 1.4, -0.97], hang: true, pinPoints: [[1, 1.4, -0.97]] })
```

A curtain gathered on its rod: `gather: { width, pleats? }` holds the whole top edge in
`pleats` even folds (default one per 10 cm of `width`) over `width` (less than the
sheet's width), centered on `at` along the sheet's width (x before `turn`), so the
sheet hangs in even pleats all the way down instead of one lopsided fold. It hangs the
sheet (`hang` is set), takes no `pin`, and needs at least 6 of the cloth's points per
pleat across the sheet (a smaller `spacing` for many pleats):

```ts
object("curtain").cloth({ size: [2.4, 2.25], at: [-0.75, 2.36, 0], gather: { width: 1.2, pleats: 7 }, spacing: 0.03 })
```

**Paint on cloth:** `.paint(region, blend?)` on a cloth object paints it in the sheet's
own flat frame, so the paint follows its folds (a name on a banner, a stripe along a
tablecloth's hem, a logo on a curtain) without guessing where the cloth ends up. Place
`region` (a shape with a material or color, as for `shape.paint`) on the sheet as it is
before it falls: x across it (0 in the middle), y down it (0 at the top edge of a
hanging sheet or the back edge of a lying one, -depth at the other), z out of its front
face (toward +z when it hangs, before `turn`; up when it lies flat). Give the region
some depth in z (a box 4 cm deep, `text(..., { depth: 0.04 })`) so it reaches both
faces. Painting does not make the cloth fall again (`examples/curtain.ts`):

```ts
object("banner").cloth({ size: [0.8, 1.3], at: [1.15, 2.36, 0], hang: true, pin: "back" })
  .material(velvet)
  .paint(text("JAZZ", { height: 0.16, depth: 0.04, align: "center" }).move(0, -0.45, 0).material(cream))
```

`spacing` (distance between its points,
default the longer side / 48, at least the longer side / 99) gives finer folds but
takes longer; `thickness` defaults to 6 mm (0.6 of the spacing when that is less, so a
napkin works too) and may be at most 0.75 of the spacing; `friction` goes from 0 to 2;
it falls for `seconds` (default 3, at most 30). When `at` is at or above y = 0 the
ground is solid too (unless the scene says `ground: false`). A flat sheet that starts inside something is an error naming what it is in (it would be
thrown out anywhere), checked for every cloth before any falls; so is a cloth so big
and thin it would take over 4 million cells to make. A cloth that is pulled apart as it
falls (a tenth of its weave stretched more than 50%: caught in or across something) is
stopped within a sixth of a second of it, with an error saying where, instead of
running for minutes into a stretched wad. Cloths that cannot reach each other fall side
by side (each then sees the scene as it was before the others; one that went where an
earlier one ended falls again after it). `inspect` (under `placed`) says how big and thick it came out and how low
it hangs, and warns when it touches nothing, slid far, or stretched (with how much
of it did). Its mesh is made straight from its worked-out surface, with flat parts
merged into bigger squares (within a tenth of its thickness; folds keep their small
ones), and it gets no "hollow space" or "crumb" warnings where it folds onto itself. The
cloth's shape is a `sheet` node: its triangles made `thickness` thick
(`{ op: "sheet", points, triangles, thickness }`, also usable by hand; a cloth's also
has `flat: [columns, rows, width, depth]`, its points being a grid over the flat sheet,
and its `paint`).

Things can stand on a cloth: an object placed `onTop` of it (or `against` or `apart`
from it, or on something placed on it, like a lid on a cup on the tablecloth) is placed
after the cloth has fallen, and is left out of the scene while it falls. A plain
`drop()` lands on what is there before the cloth.

```ts
object("plate", plate).position(0, 0, 0.2).onTop("tablecloth")
object("cup", cup).position(0.2, 0, 0.18).onTop("plate")
```

A fallen cloth is kept (on disk) and used again while the shapes where it went (and a
few centimeters round) stay the same: a change elsewhere in the scene, even close by
(the coals inside a grill under an awning), or to colors and materials, does not make
it fall again. Every cloth's own settings (size, spacing, thickness, seconds, pin) are
checked before anything is placed; whether its flat sheet starts inside something,
before any cloth falls. Where its points are far apart over a sharp edge or corner it can sink into it a
little; `inspect` says so when it is over a third of the thickness, and a smaller
`spacing` follows the edge closer.

**Strands:** an object can grow strands: hair, fur, grass, a brush's bristles, the
threads of a tassel. They grow from a surface (`on`), only where you say (`where`), and
follow a few guide curves you draw, each a list of points from root to tip. Each strand
is a mix of the guides nearest its root, turned to fit the surface where it starts:

```ts
object("hair").strands({
  on: scalp,                        // roots lie on it; strands stay out of it
  where: box([0.3, 0.2, 0.3]).move(0, 0.12, -0.02),  // roots only inside this
  fade: 0.01,                       // roots thin out over 1 cm at its edge: a soft hairline
  avoid: union(face, ears),         // more shapes the strands stay out of
  count: 40000,
  guides: [[root, ..., tip], ...],  // points from root to tip, in the object's own space
  clumps: [{ count: 300, tightness: 0.5 }, { count: 40, tightness: 0.85 }],
  curl: { radius: 0.003, every: 0.05 },
  flyaways: { share: 0.01, amount: 0.015 },
  material: hairMat,
})
```

| Option | What it does |
|---|---|
| `count` | how many strands (up to 3 million; `inspect` warns over 300,000) |
| `points` | points along each strand (default 16; 24 for long, curly hair) |
| `width` | `[root, tip]` in meters (default `[0.00012, 0.00003]`, a human hair) |
| `length`, `lengthRandom` | length as a share of the guides' (default 1), and each strand up to this share shorter (default 0.15) |
| `gather` | 0 (default): each strand keeps its own place beside the guides all the way; 1: the tips meet where the guides end (hair pulled into a ponytail) |
| `clumps` | strands pulled together toward their tips, one level per entry: `count`, `tightness` (0 to 1, how close at the tip, default 0.8), `shape` (where along the strand it forms: below 1 early, default 0.7), `random` (default 0.3) |
| `curl` | curls (`flat: true` for waves): `radius` and `every` (length of strand per turn) in meters; `random` 0 curls a clump together, 1 each strand on its own |
| `frizz` | fine random wiggle growing toward the tips, meters |
| `flyaways` | a `share` of strands that stray from their clumps by up to `amount` meters |
| `gap` | how far strands keep out of `on` and `avoid` (default the root width) |
| `seed` | another seed, other random strands; the same seed gives the same strands, byte for byte |

Strands are pushed out of `on` and `avoid` point by point, so a guide drawn a little
inside the head still gives hair on top of it. Because each guide is turned to fit the
surface under each strand, a tuft that should all go one way (a ponytail out of a
scrunchie) grows best from a flat `on` (a thin disc), not a ball. Making 50,000 strands
takes well under a second; they are kept (on disk) and made again only when their
settings or shapes change. `inspect` lists each set's strands, points, lengths and widths,
and warns when no root was found (is `on` in the object's own space?), when fewer roots
than asked fit, when a guide starts far from the surface, and when points are stuck inside
the body. An object can have a shape and strands (a scalp cap with hair on it); strands do
not work on skinned objects yet.

In the .glb each set is a node of its own (`hair_strands` for object `hair`) holding lines
(`mode` 1, two points per piece), with each point's width in a `_WIDTH` attribute and
`{"codeto3d": {"hair": {"strands", "points", "material", "meanLength"}}}` in the node's
extras. Viewers that know nothing of hair draw thin lines. `render` draws strands in all
sources (field, mesh, glb) as thin, smooth lines lit as hair (a shine along the strand and
a second, tinted one, light from behind through the edges), shadowed by the hair above
them and by the body. `examples/hair-ball.ts` is a small example;
`examples/film-head.ts` gives a girl a fringe and a ponytail.
The strands keep which clump each one is in, so game hair cards (flat strips with a
picture of hair) can later be made from the same strands.

**Shared meshes:** objects that differ only in name and where they sit (scattered
copies, or the same object written out several times as siblings) are meshed once, and
in the .glb file they all use that one mesh. 150 scattered pebbles: 1.1 MB to 31 KB, and
1.3 s to 0.01 s. A mirrored copy (`scale([-1, 1, 1])`) shares it too, and so does a copy
on another bone (`attach`): a left and a right wing are meshed once, and the right one's
node holds the mirror (glTF readers turn its triangles the right way out). Copies of the same shape under different parents share too (matched
by their mesh). Baked copies share one mesh and one set of pictures when their pictures
do not depend on where they sit: patterns in the part's own space (the default) do;
layers, wear, dirt, `space: "world"` patterns and laid-on pictures follow the world, so
then each copy keeps its own mesh and pictures, and `inspect` says why on the first copy,
naming the material and the part of it that does (`its wear`, `layer "rust" (masked by
noise laid in world space)`). Only the object's own place counts: objects that are one shape
moved inside each shape (`object("gun_1", gun.move(3, 1, 0))`) are each made and meshed on their
own, and `inspect` names them and says to place them with `.position(...)` instead (the
same for 4 or more moved copies in one object's union).
A windmill farmyard with 192 tulips and 5 chickens: 227 meshes to 39, 21.0 MB to 18.1 MB.
`inspect` also flags an object of 20,000+ triangles that is mostly 4 to 500 copies made
with `repeat(...)`: in one object they stay in the file once per copy (copies that come
within two cells of each other are also meshed together, each copy again); as objects
of their own the shape is made once and shares one mesh. Copies apart from each other
are made once and placed (108 brass pulls: 26 s of work to 0.3 s), and copies of
flat-sided parts (boxes, extruded outlines) are made exactly from their corners like
separate boxes (108 drawer fronts: 21 s to 0.03 s).

**Levels of detail (LODs):** `.lods(0.4, 0.1)` adds simpler copies of an object's mesh,
with up to 40% and 10% of its triangles, for when it is far away. Shape comes first:
a level never moves the surface more than about 2 pixels where it shows, never folds
through a thin wall, and keeps borders between materials, so it may keep more
triangles than asked. A level that cannot get a fifth smaller than the one before (a
plain box) is left out; `inspect` says how many. Far levels get smaller baked
pictures. A game engine shows the
simple one when the object is small on screen. `settings: { lods: [...] }` gives them
to every object; an object's own `.lods()` wins. Up to 4 levels, each smaller than the
one before. They go in the .glb with the MSFT_lod extension; a reader that does not
know it just shows the full mesh. Objects that bend with a skeleton get none.

**Collision shapes:** `.collision("auto")` gives an object a simple shape that a
physics engine uses to know where it is solid. It is fitted to the finished mesh and
holds all of it. Kinds: `"box"`, `"sphere"`, `"capsule"` (a pill), `"cylinder"`,
`"hull"` (wraps the object tightly with no dents: a cup's hull has no hole),
`"mesh"` (the triangles themselves, at most 1000; for still things like floors and
buildings), `"auto"` (the simple shape that fits within 15%, else a hull), and
`"none"`. `settings: { collision: "auto" }` gives one to every object. The shape goes
in the .glb on a child node `{name}_collider` with KHR_physics_rigid_bodies and
KHR_implicit_shapes (Godot and Babylon.js read them; Blender needs the Khronos
physics add-on, without it the collider nodes load as empty objects); it is still,
and the engine can make it move. A round shape on an object stretched more one way
than another becomes a hull (a box stays a box if stretched along its own sides).
`inspect` shows the shape written and how much of it the object fills, and warns
when that is under half, when the object is mirrored, and when collision on a
group makes nothing (a cup or a chair collides as its outside:
give its parts their own objects with collision). Objects with a skeleton get none.

## Status and roadmap

Working now: primitives, booleans and smooth blends with color blending, space and surface
operations, object hierarchy, materials, named parts, shape reuse, glTF export (validated with zero issues by the Khronos
validator), PNG previews, inspect reports, WASM and native builds.

Next:

0. ~~**Evaluator rewrite**: tape, interval arithmetic, per-region pruning.~~ Done. It is
   7–32× faster on many-part models, and the holes on distorted shapes are gone.
0. ~~**IR v2**: materials, names, reusable defs.~~ Done. Version 1 files still load.
0. ~~**Meshing rebuild**: dual contouring with sharp edges, simplification within a
   tolerance or to a triangle budget, crease normals.~~ Done. Known limits: details
   thinner than about a voxel can vanish, merge or break into pieces (`inspect` reports
   pieces); the grid is uniform, so very fine detail on a large object needs a small
   voxel everywhere.
0. ~~**Test suite:** golden images, fuzzing, benchmarks.~~ Done. Fuzzing found and fixed
   holes where approximate fields reach past their bounds, non-manifold edges where
   surfaces touch, and non-deterministic simplification.
1. ~~**Rigging spike.**~~ Done: bones bound to named parts, weights from the shape
   tree, glTF skins (0 validator issues), posed and weight previews, bones in
   `inspect`. Findings and the plan for 3 and 4: `docs/rigging-spike.md`.
2. **More modeling:** sweeps along curves, loft, more 2D profile tools (curves, offsets).
   Extrude, revolve, tapered capsules, torus arcs, plane cuts and radial repeat are done.
3. ~~**Rigging:** bones, skin weights derived from the shape tree, glTF skins.~~ Done:
   bone orientation, weight control (blend, strength, smoothing), clothes that follow
   the skin, bones drawn in previews, weight stats in `inspect`, three.js and Blender
   import checks, a rigged golden fixture and skeleton fuzzing.
4. **Animation:** keyframes and procedural motion, exported as glTF animations. Started:
   clips of named poses (`rig.clip`), exported as glTF animations.
5. ~~**UVs and texture baking**~~ Done (`settings({ textures: true })`): color, normal
   and metal/roughness pictures, checked in three.js and Blender, and surface patterns
   (wood, brushed metal, fabric, stone, rust, grain). Next: the mesh preview showing the pictures.
   OBJ with quads is done (`-o model.obj`, `--quads` for rows that follow the shape);
   STL and FBX later.
6. ~~**Agent tooling:** a single native CLI that runs `.ts` directly through an
   embedded JS runtime, with the docs built in.~~ Done (`codeto3d docs`, `codeto3d
   init`). Next: model parameters (`param("height", 0.36, { min, max })`) shown as
   sliders in `codeto3d view` that write back to the code, and `--set height=0.4`.
7. **GPU evaluation** with `wgpu` (WebGPU in browsers; Vulkan, Metal and DirectX natively).

Known issues and follow-ups (not yet scheduled):

- **Thin features:** walls and details thinner than about a voxel break into pieces
  (the bent plate in `tests/fixtures/distort.json` is 11 pieces). Fix: an adaptive grid
  (finer cells near thin or detailed regions), or a warning in `inspect` that names the
  thin part and suggests a voxel size.
- **Field preview artifacts:** shapes whose field changes faster than true distance
  (strong `displace`, `twist`) can show black speckles in `render --source field`. Rays
  step by the field divided by each part's own Lipschitz bound, used only near that
  part (so one bumpy rock no longer slows or punches holes in the whole picture); the
  bound for noise is an estimate. The exported mesh is not affected.
- **Golden images across platforms:** generated on macOS (Apple Silicon); they also pass
  unchanged on Windows (x64). Linux not checked yet.
- **CI:** `.github/workflows/ci.yml` runs `cargo test`, the WASM and TypeScript build,
  the example type-check and the three.js import check on Windows, macOS and Linux.
  `.github/workflows/release.yml` builds the binaries when a `v*` tag is pushed.
- **Trig-heavy models run slower than in Node:** the built-in JS engine (QuickJS) is an
  interpreter. Most models evaluate in tens of milliseconds, but code that loops over
  thousands of `Math.sin`/`Math.cos` calls (the clock example: 1.9 s, Node 0.2 s) is slower.
- **`codeto3d view` needs internet:** the page loads three.js from a CDN.
- **Flaky test:** `bands_and_skins::a_weights_only_change_keeps_the_mesh` fails about one
  run in ten. It shares the on-disk object cache with earlier runs (its size comes from
  the process id), so a mesh kept by an earlier run can be found.
- **Native engine from the npm CLI:** in a source checkout, the CLI uses
  `target/release/codeto3d` when it is at least as new as the WebAssembly build (about
  20x faster: the WebAssembly runs on one thread). `CODETO3D_NATIVE=path` picks a binary,
  `CODETO3D_NATIVE=0` turns it off.
- **Speed:** simplification dominates build time (mug: about 0.1 s meshing and 0.2 s
  simplifying natively). The shading check made bumpy shapes slower and bigger (a bonsai
  with lumpy foliage: 0.9 s and 0.7 MB before, 6.5 s and 2.3 MB now). The npm CLI is about 5x slower than the native one, likely
  because the WASM build is single-threaded (try wasm threads).

