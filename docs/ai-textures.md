# Painting a model with an AI image tool

The engine does the two ends of the job and leaves the middle (the AI call) open,
because that needs a service the user picks (and pays for).

```
model.ts ──guides──> pictures per view ──[AI image tool]──> <view>.png ──fromViews──> model.ts
                     + cameras.json                          (same framing)            (textures)
```

## 1. Guide pictures

```sh
codeto3d guides model.ts -o model-guides --views front,right,back,left,top,iso --size 1024
```

Per view, with the same cameras as `render`:

| file | what it is | give it to the tool as |
|---|---|---|
| `<view>.shaded.png` | the preview: shape, light, current materials | the starting picture (image to image), or a reference |
| `<view>.color.png` | the surface's own colors, no light, transparent background | the starting picture when the colors are already roughly right |
| `<view>.normal.png` | which way each pixel faces, camera frame (red right, green up, blue toward the camera) | a normal-map guide (ControlNet "normal") |
| `<view>.depth.png` | near white, far dark, background black | a depth guide (ControlNet "depth") |
| `<view>.material.png` | a flat color per material (names in `cameras.json`) | masks: "paint the red areas as leather" |
| `<view>.object.png` | a flat color per object | masks per part |
| `cameras.json` | each camera exactly; the mask colors and names | not for the tool: `fromViews` reads it |

A depth or normal guide (or both) is what keeps the tool's picture lined up with the
model. Plain text-to-image without a guide will not line up.

## 2. What to ask the image tool for

- **The same framing.** Same size, same camera, the object exactly where it is in the
  guide picture (no cropping, zooming, turning or moving). Use the depth or normal
  picture as a structure guide at high strength.
- **No light baked in.** Flat, even light, no shadows, no highlights or reflections,
  no ambient occlusion: the colors of the surface itself ("albedo", "flat texture",
  "unlit"). The engine adds light, shine and shadow itself; a highlight painted into
  the picture would sit on the model whatever the light.
- **Plain background.** Anything off the object is never used, but a background that
  bleeds into the edges tints them. Transparent (PNG alpha) is best.
- **Consistent views.** The same pattern and colors from every side (a generator that
  takes several views at once, or the first view as a reference for the others). Where
  two views see the same spot they are blended; if they disagree, the blend is a
  mix of both.
- **Material masks** for "only here": generate per material with the
  `<view>.material.png` mask, then paint each part with `fromViews(dir, { material })`.

Prompt sketch: "flat albedo texture of a <thing>, <style>, evenly lit, no shadows, no
highlights, no reflections, same composition as the guide, plain white background".

## 3. Back onto the model

Save each picture as `<view>.png` (or `.jpg`) next to `cameras.json`:

```ts
import { fromViews } from "codeto3d";
const painted = fromViews("model-guides");
export default scene(object("kettle", kettle.paint(painted)).add(object("handle", handle.paint(painted))));
```

Each spot takes its color mostly from the view that sees it most squarely, blending
smoothly between views (no seams); what something hides from a view is not taken from
it; spots no view sees keep the model's own color (add a `bottom` view, or a few
`yaw:pitch` views, for those). `render --source glb` shows the result as baked into the
file. `fromViews` also takes `views`, `files`, `region`, `material`, `roughness` and
`metallic` (see the README).

## What is left

- **The AI call itself.** Which service (a hosted image API, a local Stable Diffusion
  with ControlNet, a multi-view generator) is the user's choice; it needs their account,
  key and prompt. A script would: run `guides`, send each `<view>.depth.png` (and maybe
  `<view>.shaded.png` or `.color.png`) with the prompt, save the answers as `<view>.png`,
  then build.
- **Light taken out of pictures.** If the tool bakes in light anyway, nothing here
  removes it; a "de-lighting" step (or a prompt that works) is needed.
- **Views that disagree.** Blending hides small differences; big ones (a different
  pattern on each side) show as a soft mix where views meet. Generating all views
  together, or each with the previous one as a reference, avoids it.
- **Roughness and metal from pictures.** Only color comes back from the views
  (`roughness` / `metallic` set one value for the covered area).
