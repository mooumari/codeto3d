# codeto3d cheatsheet

You write a TypeScript file that builds a 3D model from math shapes (signed distance
fields), then use the `codeto3d` command to look at it, check it and export it (.glb).
More on any topic: `codeto3d docs <topic>` (list at the end). First model, step by
step: `codeto3d docs quickstart`.

## Conventions

- Meters. +Y is up, the model's front faces +Z, +X is the model's left (on the right
  of the `front` view). Angles in degrees.
- Primitives are centered at the origin; sizes are full sizes (not half sizes).
- Shapes are immutable: every method returns a new shape.
- `.rotate()` and `.scale()` work around the origin, not the shape's middle: build a
  part at the origin, turn it, then `.move()` it (or use `rotateAround`).
- A model file default-exports a `scene(...)`, an `object(...)`, a shape, or an array.
  Import other files with the `.ts` ending: `import { chair } from "./chair.ts"`.

```ts
import { cylinder, material, object, scene, smoothSubtract, smoothUnion, torus } from "codeto3d";

const glaze = material({ name: "glaze", color: "#f4efe6", roughness: 0.3 });
const outer = cylinder(0.045, 0.1, 0.004);
const handle = torus(0.026, 0.0065).rotate(90, 0, 0).move(0.045, 0, 0);
const cavity = cylinder(0.04, 0.1).move(0, 0.005, 0);

export default scene(
  object("mug", smoothSubtract(0.002, smoothUnion(0.008, outer, handle), cavity))
    .material(glaze)
    .position(0, 0.05, 0), // stand it on the floor (y = 0)
);
```

## The loop (do this every time)

1. Write or change the model file.
2. `codeto3d render model.ts -o out.png` and look at the picture. Zoom in on what you
   changed: `--views front,iso`, `--zoom 0,1.2,0.1,0.2` (point and radius), `--zoom part`.
3. `codeto3d check model.ts`: overlaps, gaps, floating things. `codeto3d inspect
   model.ts --summary`: sizes, triangles, warnings. Read the warnings; they name the part.
4. Fix and repeat. When it looks right: `codeto3d build model.ts -o model.glb`, then
   `codeto3d render model.glb` to see the exported file itself (baked textures and all).

## Shapes

| call | notes |
| --- | --- |
| `sphere(r)`, `ellipsoid([rx, ry, rz])` | radii |
| `box(size \| [w, h, d], round?)` | `round` rounds the edges inside the size |
| `cylinder(r, h, round?)` | along Y |
| `capsule(from, to, r, rEnd?)` | between two points; `rEnd` tapers (0: a rounded point) |
| `cone(bottomR, topR, h)` | along Y |
| `torus(majorR, minorR, arcDegrees?)` | ring in the XZ plane; an arc is centered on +Z |
| `prism(sides, bottomR, topR, h)` | flat sides (a nut, a pyramid with one radius 0) |
| `wedge(degrees, r, h)` | cake slice around Y, centered on +X |
| `extrude(points, depth, round?, axis?)` | 2D outline `[[x, y], ...]` made thick along Z (`axis: "y"`: a floor plan `[x, z]`) |
| `revolve(points, { smooth? })` | outline `[[radius, height], ...]` spun around Y (a lathe) |
| `tube(points, r, { radiusEnd?, smooth?, closed? })` | round tube through 3D points (cables, handles, tails) |
| `helix(r, pitch, turns, wire)` | coil spring rising from the origin along Y |
| `text(str, { height?, depth?, font?, align? })` | letters standing in the XY plane, read from +Z |
| `meshShape("file.glb", { node?, scale? })` | a mesh file as a solid shape |

2D helpers for outlines: `curve(points)` (smooth through the corners),
`roundRect(w, h, r)`, `offsetOutline(points, distance)` (even walls: the inside of a
bottle is `revolve(offsetOutline(profile, -wall, { lathe: true }))`).
`random(seed)` gives repeatable random numbers: `const rnd = random(1); rnd(a, b)`.

## Combine

- `union(a, b, ...)`, `subtract(base, ...cuts)`, `intersect(a, b, ...)`
- `smoothUnion(k, ...)`, `smoothSubtract(k, base, ...)`, `smoothIntersect(k, ...)`:
  `k` is the blend distance in meters. Also as methods: `a.smoothUnion(0.01, b)`, `a.add(b)`.
- A smooth blend adds material where shapes meet (flat faces bulge near the seam).
- Make cutters a little longer and wider than the wall they cut through.

## Move and reshape (methods on a shape)

- `.move(x, y, z)`, `.rotate(x, y, z)`, `.scale(s | [x, y, z])`
- `.rotateAround(pivot, x, y, z)`, `.scaleAround(pivot, s)` (a door on its hinge)
- `.aim(from, to)`: points the shape's +Y from `from` to `to` (build legs and spokes
  standing up, then aim them).
- `.mirror("x")`: keeps the +X side and copies it onto -X. Build one half on +X.
- `.repeat(spacing, count)`: grid of copies centered on the origin (repeat, then move).
- `.radialRepeat(n)`: n copies around Y (move off the axis first; copies must stay in
  their wedge). `around(shape, n)` when copies overlap.
- `.round(r)` (grows by r, rounds edges), `.shell(t)` (hollow, wall t inside the
  surface; ends stay closed), `.slice(normal, offset?)` (cut by a plane, keep the side
  away from the normal: `sphere(1).slice([0, 1, 0])` is the bottom half).
- `.twist(degPerUnit)`, `.bend(degPerUnit)`, `.displace(amplitude, frequency, seed?)`
- `.warp([{ kind: "move" | "scale" | "swell", at, radius, by }])`: soft sculpt brushes.
- `.dropOnto(target, { gap?, align? })`, `.onSurface(target)`: rest a part on another
  shape in the same object (eyelets on a shoe, laces along it).
- `band(shape, { axis, from, to, thickness, gap?, round? })`: a thin shell hugging a
  surface over a range of angles (eyelids, visors, lids).
- Soft, puffy shapes (cushions, pillows, dough): a `box(size, round)` with a big round,
  or an ellipsoid, then `.warp([{ kind: "swell", ... }])` to puff it up.
- `.name("hand_l")`: labels a part for `inspect`, `--zoom`, rigging and errors.

## Color and materials

```ts
const steel = material({ name: "steel", color: "#9aa0a6", metallic: 1, roughness: 0.35 });
const oak = material({ name: "oak", color: "#b07a45",
  pattern: { kind: "wood", axis: "x", scale: 0.012, color2: "#6b3f1d" } });
part.material(steel);   // or object(...).material(steel)
part.color("#d64545");  // color only
```

- Options: `color`, `metallic`, `roughness`, `emissive` (glow), `opacity`, and film
  options `clearcoat`, `sheenColor`, `transmission` + `ior`, `subsurface`, `specular`.
- `pattern: { kind }`: `wood`, `brushed`, `spun`, `fabric`, `stone`, `rust`, `grain`,
  `scales`, `hair`, `bricks`. Pick a `scale` big enough to see at the size the model
  is viewed: patterns finer than a pixel fade to one flat shade. Also `wear: {...}` (chipped edges), `dirt: {...}`
  (creases), `layers: [...]` with masks `edges()`, `crevices()`, `facing()`, `noise()`,
  `height()`, `streaks()`, `within()`, `exposed()`.
- Inner colors win: `box(...).material(leather).color("#f00")` stays leather-colored.
  Put the color inside: `box(...).color("#f00").material(leather)`.
- Same `name` + same settings = one material. Each material is one glTF material.

## Paint (decoration without changing the shape)

- `shape.paint(region.color("#fff"), blend?)`: colors the surface inside a 3D region.
  The region must cross the surface (sink it in); it paints every surface inside it.
- Lines on a curved surface: paint with a thin slab (`box([0.004, 1, 1])` turned into place).
- Drawings and stickers (logos, faces, labels on curved faces, no depth to guess):

```ts
const smile = drawing()
  .line([[-0.03, 0], [0, -0.015], [0.03, 0]], 0.006, { smooth: true })
  .dot([-0.02, 0.03], 0.01).dot([0.02, 0.03], 0.01);
head.paint(sticker(smile, { from: [0, 1.5, 1], toward: [0, 1.5, 0] }).color("#111"));
```

  `drawing()` pieces: `.line(points, width, { widthEnd?, smooth?, closed? })`,
  `.fill(points)`, `.dot(at, size)`, `.spiral(...)`, `.leaf(from, to, width)`;
  arrange with `.add()`, `.move()`, `.rotate()`, `.scale()`, `.flip("x")`.
  The sticker's origin lands on `toward`, x right and y up as seen from `from`; sizes
  are meters. `font("arial").text("HELLO", { height: 0.02 })` is a drawing too.
- `image("label.png", { from, toward, size })`: a picture projected onto the surface.

## Objects and scenes

```ts
export default scene(
  object("table", tableShape),
  object("cup", cupShape).position(0.2, 0, 0).onTop("table"),  // rests on the table
  object("lamp", lampShape).position(-1, 2, 0).drop(),         // falls onto what is below
  object("car", bodyShape).add(object("wheel", wheelShape).position(0.6, 0.3, 0.8)), // children move with their parent
);
```

- `object(name, shape?)` is one mesh in the exported file; `group(name, ...children)`
  has no shape. Sibling names must differ.
- `.position()`, `.rotation()`, `.scale()`, `.material()`, `.add(...)`.
- Detail: the scene defaults to 160 voxels across its largest side.
  `.voxelSize(m)` on an object for finer detail (details thinner than about 1.5 voxels
  break up). `.tolerance(m)`, `.maxTriangles(n)`, `.lods(0.4, 0.1)`, `.collision("auto")`.
- Rounded edges: a rounded `box`, `cylinder` or `extrude` (convex outline) alone in
  an object, or a union of them apart from each other (a keyboard's keys), is made
  straight from its shape in a few clean rows, at any round. Joined or cut, the grid
  makes it, and there the round decides the count: sharp (0) costs nothing, 2 voxels
  or more simplifies to a few rows, about one voxel leaves a strip of tiny triangles
  along the whole edge. `.maxTriangles(n)` caps the count by letting the surface move
  (it says how far).
- Textures: `settings({ textures: true })` or `.textureSize(2048)` on one object bakes
  color, normal and roughness pictures (needed for fine painted lines in the .glb).
- Placing by contact: `.onTop("table")`, `.against("wall", [-1, 0, 0])`, `.drop()`,
  `.apart("wall")`, `.settle()` (falls and tips over), `.scatter({ count, on, area })`.
  Set x, z and the turn with `.position()` and `.rotation()` first; placing only
  changes the position (`settle` also turns it). Targets are other objects, not parents.
- Soft things: `object("cable").rope({ from, to, length, radius })`,
  `.strap({ around, at, width, thickness })`, `object("cloth").cloth({ size, at })`,
  `object("hair").strands({ on, guides, count })`.

## Rigging and animation

```ts
const rig = skeleton(
  bone("hips", { head: [0, 0.35, 0], tail: [0, 0.65, 0], parts: ["torso"] },
    bone("arm_l", { head: [0.26, 0.6, 0], tail: [0.42, 0.4, 0.08], parts: ["arm_l"] })),
)
  .pose("wave", { arm_l: { rotate: [0, 0, 110] } })
  .clip("wave", [[0, "rest"], [0.5, "wave"], [1, "rest"]], { loop: true });
object("creature", body).skeleton(rig)
  .add(object("hat", hat).attach("hips"));    // rigid child riding a bone
```

- Bones move the shape parts named in `parts` (set with `.name()`); weights come from
  the shape tree. `render --pose wave`, `render --source weights`, `build --pose wave`.
- Pose options per bone: `rotate`, `translate`, `twist`, `{ axis, angle }`,
  `reach: [x, y, z]` (with `chain`, `pole`). Child `.followSkin()` for clothes.

## Command line

| command | what it does |
| --- | --- |
| `render model.ts [-o out.png]` | PNG preview; `--views front,right,top,iso,30:15`, `--zoom`, `--object`, `--size`, `--source field\|mesh\|wireframe\|weights\|glb`, `--pose` |
| `check model.ts` | overlaps, near-touches, floating and buried objects, with the move that fixes each |
| `inspect model.ts [--summary] [--object name]` | JSON report: sizes, triangles, parts, pieces, warnings |
| `query model.ts --between a,b` | exact distance or overlap between two objects (also `--ray`, `--closest`) |
| `build model.ts [-o out.glb\|out.obj]` | export glTF (or OBJ; `--quads`) |
| `view model.ts` | live 3D view in the browser, rebuilds on save |
| `compare model.ts photo.png --view auto` | the model next to a picture, with the differences |
| `guides model.ts -o folder` | pictures for painting the model in an image tool |
| `ir model.ts` | the scene as JSON |
| `docs [topic]` | this sheet, or one topic in full |

## Common mistakes

- Rotating or scaling a part after moving it: it swings around the origin. Turn first, move last.
- `.mirror("x")` on a part built on the -X side: it disappears (only +X is kept).
- A paint region that doesn't reach the surface paints nothing; use a `sticker` on curves.
- Details thinner than about 1.5 voxels come out ragged or vanish: give the object a
  `.voxelSize()` (inspect says which part is too thin).
- Fine painted lines look blurred in the .glb: give the object `.textureSize(2048)` and
  check with `render model.glb`.
- Cutting with a cutter exactly as deep as the wall leaves a skin: make it longer.
- `.repeat()` after `.move()` leaves one copy or none. Repeat first, then move.
- Things floating above the floor or sunk into each other: run `check`, or place them
  with `onTop`, `drop` and `against` instead of guessing heights.
