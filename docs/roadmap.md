# Status, roadmap and known issues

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
