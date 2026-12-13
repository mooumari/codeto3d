# How codeto3d works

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
| `crates/cli` | The `codeto3d` command: runs model files in its built-in JavaScript engine (QuickJS, with oxc for TypeScript), the live viewer, `init` and `docs` |
| `crates/wasm` | WebAssembly bindings of the kernel |
| `packages/codeto3d` | The TypeScript API, the guides (`guide/`: cheatsheet, quickstart, reference), and the npm package for Node and browsers (`codeto3d/node`) |
| `examples` | Example models (`rigged.ts`: the creature with a skeleton and poses) |
| `docs` | Design notes (`rigging-spike.md`; `ai-textures.md`: painting a model with an AI image tool) |
