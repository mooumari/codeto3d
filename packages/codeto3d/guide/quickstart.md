# codeto3d quickstart

Your first model in about five minutes: a little lamp, built from code, checked, and
exported as a .glb you can open in Blender, Godot, Unity or three.js.

## 1. Install

codeto3d is one program, `codeto3d`. It runs your model files itself: no Node, no npm.
On macOS or Linux:

```sh
curl -fsSL https://raw.githubusercontent.com/mooumari/codeto3d/master/install.sh | sh
```

On Windows, in PowerShell:

```powershell
irm https://raw.githubusercontent.com/mooumari/codeto3d/master/install.ps1 | iex
```

Or download the `.zip` from https://github.com/mooumari/codeto3d/releases and put
`codeto3d.exe` on your PATH. Or build it from source with Rust:
`git clone https://github.com/mooumari/codeto3d.git && cd codeto3d && cargo install --path crates/cli`.

Check it works: `codeto3d help`.

## 2. Make a folder and a model file

```sh
mkdir my-models && cd my-models
codeto3d init             # types for your editor, a tsconfig.json and a starter model.ts
```

`init` is optional: the engine runs model files without it. It lets your editor (and
`tsc`) know what `import ... from "codeto3d"` holds, so you get completion and errors as
you type. Model files can import "codeto3d" and your own files (`./parts.ts`), not
packages from npm.

Create `lamp.ts`:

```ts
import { cone, cylinder, material, object, scene, sphere, subtract, union } from "codeto3d";

const brass = material({ name: "brass", color: "#c9a227", metallic: 1, roughness: 0.3 });
const shadeCloth = material({ name: "shade", color: "#f3e6c8", roughness: 0.9 });
const bulbGlow = material({ name: "bulb", color: "#fff6d8", emissive: "#ffd27a" });

// Sizes are in meters, Y is up, the front faces +Z.
const base = cylinder(0.09, 0.02, 0.006).move(0, 0.01, 0);
const pole = cylinder(0.008, 0.36).move(0, 0.2, 0);
// The shade: a cone minus a slightly smaller, taller cone, so it is open at both ends.
const shade = subtract(cone(0.13, 0.07, 0.14), cone(0.126, 0.066, 0.15)).move(0, 0.4, 0);
const bulb = sphere(0.03).move(0, 0.405, 0).material(bulbGlow); // sits on the pole's top

export default scene(
  object("lamp", union(base, pole, bulb)).material(brass), // the bulb keeps its own material
  object("shade", shade).material(shadeCloth),
);
```

## 3. Look at it

```sh
codeto3d render lamp.ts
```

This writes `lamp.png` with four views: front, right, top and a perspective view.
Open it. Want a closer look? `codeto3d render lamp.ts --views iso --zoom shade`.
Or open a live 3D view in the browser that updates every time you save:

```sh
codeto3d view lamp.ts
```

## 4. Check it

```sh
codeto3d check lamp.ts             # does anything float, overlap or nearly touch?
codeto3d inspect lamp.ts --summary # sizes, triangle counts and warnings
```

`check` says: "shade touches nothing: it floats 33 cm above the ground". True: nothing
holds the shade up. A real lamp holds it with a hub on the pole and a few spokes. Add
them to the shade (and add `box` to the import line):

```ts
const hole = cylinder(0.0085, 0.05).move(0, 0.36, 0);              // just wider than the pole
const hub = subtract(cylinder(0.014, 0.012).move(0, 0.36, 0), hole);
const spokes = subtract(
  union(box([0.235, 0.003, 0.003]), box([0.003, 0.003, 0.235])).move(0, 0.36, 0),
  hole,
);
// ...
  object("shade", union(shade, hub, spokes)).material(shadeCloth),
```

Run `check` again: the shade now touches the lamp, and
nothing floats. Warnings in `inspect` name the part they are about and say what to
change.

## 5. Export

```sh
codeto3d build lamp.ts             # writes lamp.glb
codeto3d render lamp.glb           # look at the exported file itself
```

Each `object` becomes its own named mesh in the .glb, with its materials.

## Next

- `codeto3d docs`: the cheatsheet, everything on one page.
- `codeto3d docs <topic>`: one topic in full (`paint`, `materials`, `rigging`, ...).
- The examples folder in the repository: a mug, a toolbox, a rigged creature, a
  roadster, a shop interior.

Tips that save time:

- Build each part at the origin, turn it, then move it into place.
- Change one thing, render, look. The engine keeps what did not change, so the next
  render is quick.
- Using an AI coding agent? Tell it: "Use the `codeto3d` command for 3D models. Run
  `codeto3d docs` first, and render to check your work."
