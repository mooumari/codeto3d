# Contributing to codeto3d

## Building from source

You need Rust. The repo pins its version in `rust-toolchain.toml`, and rustup installs it
on its own the first time you build.

```sh
cargo build --release -p codeto3d-cli    # target/release/codeto3d
cargo test --release --workspace
```

`crates/core` is the engine, `crates/cli` the `codeto3d` command (with the JavaScript
engine that runs model files), `crates/wasm` the WebAssembly build. See
[docs/architecture.md](docs/architecture.md) for how they fit together.

The npm package (`packages/codeto3d`, built with `npm install && npm run build`, needs
Rust with the `wasm32-unknown-unknown` target, `wasm-pack` and Node ≥ 22.18) is the same
API for use from Node or the browser:

```ts
import { buildGlb, renderPng, inspect } from "codeto3d/node";
```

The viewer's copy of three.js (`crates/cli/assets/three.min.js`) is made by
`node scripts/vendor-three.mjs` after `npm install`; run it again when the three.js
version in `package.json` changes.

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
