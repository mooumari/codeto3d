# codeto3d

**Build 3D models from code.** Write a few lines of TypeScript, get a game-ready `.glb`.
Made for AI agents first, and for people too.

<table>
  <tr>
    <td><a href="examples/roadster.ts"><img src="docs/images/roadster.jpg" width="200" alt="A red roadster driven by a monkey"></a></td>
    <td><a href="examples/kiez-laden.ts"><img src="docs/images/kiez-laden.jpg" width="200" alt="A small corner shop with shelves and people"></a></td>
    <td><a href="examples/sabertooth/model.ts"><img src="docs/images/sabertooth.jpg" width="200" alt="A sabertooth skeleton on a stand"></a></td>
    <td><a href="examples/carousel-horse/model.ts"><img src="docs/images/carousel-horse.jpg" width="200" alt="A carousel horse"></a></td>
  </tr>
  <tr>
    <td><a href="examples/backpack/model.ts"><img src="docs/images/backpack.jpg" width="200" alt="An orange hiking backpack"></a></td>
    <td><a href="examples/film-head.ts"><img src="docs/images/film-head.jpg" width="200" alt="A stylized head of a child"></a></td>
    <td><a href="examples/oil-drum.ts"><img src="docs/images/oil-drum.jpg" width="200" alt="A rusty blue oil drum"></a></td>
    <td><a href="examples/rigged.ts"><img src="docs/images/creature.jpg" width="200" alt="A green creature with a top hat, waving"></a></td>
  </tr>
</table>

<sub>Every model above is a code file in <a href="examples">examples/</a>. Click one to read it.</sub>

## Why codeto3d

- **Shapes are math, not polygons.** Spheres, boxes, curves and outlines, joined, cut and
  smoothly blended. No vertices to push, no topology to fix: the engine makes clean meshes.
- **Agents can check their own work.** `render` draws pictures, `check` finds parts that
  overlap, float or almost touch, and `inspect` reports sizes and problems, all as text an
  agent can read.
- **One program, nothing else to install.** `codeto3d` runs your `.ts` files itself. No
  Node, no npm, no build step.
- **Real output.** glTF (`.glb`) with materials, baked textures, skeletons and animations,
  checked in Blender and three.js. OBJ with four-sided faces too.

## Install

macOS and Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/mooumari/codeto3d/master/install.sh | sh
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/mooumari/codeto3d/master/install.ps1 | iex
```

Or download the `.zip` from [releases](https://github.com/mooumari/codeto3d/releases) and put
`codeto3d.exe` on your PATH. From source: see [CONTRIBUTING.md](CONTRIBUTING.md).

## A first model

<table>
<tr>
<td>

```ts
// mug.ts
import { cylinder, object, scene, smoothSubtract, smoothUnion, torus } from "codeto3d";

const outer = cylinder(0.045, 0.1, 0.004);
const handle = torus(0.026, 0.0065).rotate(90, 0, 0).move(0.045, 0, 0);
const cavity = cylinder(0.04, 0.1).move(0, 0.005, 0);

export default scene(
  object("mug", smoothSubtract(0.002, smoothUnion(0.008, outer, handle), cavity))
    .material({ color: "#f4efe6" }),
);
```

</td>
<td><img src="docs/images/mug.jpg" width="220" alt="The mug"></td>
</tr>
</table>

```sh
codeto3d render mug.ts    # mug.png: front, right, top and perspective views
codeto3d build mug.ts     # mug.glb, ready for Blender, Godot, Unity or three.js
codeto3d view mug.ts      # live 3D view in your browser, rebuilt every time you save
```

New here? The [quickstart](packages/codeto3d/guide/quickstart.md) builds a lamp in five
minutes. In a folder of your own, `codeto3d init` adds editor types and a starter model.

## For AI agents

Put one line in your project's `AGENTS.md` or `CLAUDE.md`:

> Use the `codeto3d` command for 3D models. Run `codeto3d docs` first, and render to check your work.

`codeto3d docs` prints the [cheatsheet](packages/codeto3d/guide/cheatsheet.md): the
conventions, every function, the commands and the mistakes to avoid, on one page.
`codeto3d docs <topic>` prints one part of the [API reference](packages/codeto3d/guide/reference.md)
in full.

## The live viewer

`codeto3d view model.ts` opens the model in your browser and rebuilds it on every save.
It lists the problems `check` finds, and lets you measure, cut, and look at materials,
wireframe or bones. It works offline.

<img src="docs/images/viewer.jpg" alt="The codeto3d viewer showing the roadster and a list of problems">

## Commands

| Command | What it does |
|---|---|
| `render` | PNG pictures from any angle: the exact shape, the mesh, or a finished `.glb` |
| `build` | A `.glb` (or `.obj`), optionally frozen in a pose |
| `view` | Live 3D view in the browser, rebuilt on save |
| `check` | What overlaps, almost touches, floats or sinks below the ground |
| `inspect` | Sizes, triangle counts, pieces and warnings, as JSON or a summary |
| `query` | Distances between parts, rays, closest points, sliding one part onto another |
| `compare` | Draws the model from a photo's angle and shows where they differ |
| `docs`, `init` | The cheatsheet and reference; set a folder up for models |

`codeto3d help` shows every option.

## What it can do

Primitives, outlines (extrude, revolve), tubes along paths, booleans and smooth blends,
mirroring and repeats, bends and twists, procedural surfaces (wood, rust, stone, fabric,
bricks), text and fonts, hair and fur, ropes and chains, cloth, skeletons with skin
weights, poses and animation clips, collision shapes, levels of detail and baked
textures. The [reference](packages/codeto3d/guide/reference.md) covers each one.

## More

- [Quickstart](packages/codeto3d/guide/quickstart.md) · [Cheatsheet](packages/codeto3d/guide/cheatsheet.md) · [API reference](packages/codeto3d/guide/reference.md)
- [How it works](docs/architecture.md) · [Roadmap and known issues](docs/roadmap.md) · [Contributing](CONTRIBUTING.md)

**Status:** early preview (0.1). The API can still change between 0.x releases.

MIT license, see [LICENSE](LICENSE).
