// Clean product: a smartphone. Tests sharp-but-rounded edges, glossy glass, brushed metal,
// a glowing screen, small printed text. Nothing to hide behind: no wear, no dirt.
import { cylinder, extrude, font, material, object, roundRect, scene, union } from "codeto3d";

const W = 0.0715;
const H = 0.147;
const D = 0.0078;
const front = D / 2;
const back = -D / 2;

const frame = material({
  name: "aluminium",
  color: "#c7cad0",
  metallic: 1,
  roughness: 0.3,
  pattern: { kind: "brushed", axis: "y", scale: 0.0008, bump: 0.2 },
});
const backGlass = material({ name: "back_glass", color: "#2c3e50", roughness: 0.12 });
const screen = material({ name: "screen", color: "#06080c", roughness: 0.04, emissive: "#1b3d73", emissiveStrength: 0.7 });
const bezel = material({ name: "bezel", color: "#050507", roughness: 0.05 });
const lensGlass = material({ name: "lens", color: "#0a0c10", roughness: 0.02 });
const silver = material({ name: "logo", color: "#d9dde3", metallic: 1, roughness: 0.2 });

const f = font("arial");

// Body: a rounded slab, front and back rims softly rounded.
const slab = extrude(roundRect(W, H, 0.011), D, 0.0022);
// Side buttons: outlines seen from the side (points are [z, y]), thin along x.
const button = (len: number) => extrude(roundRect(0.0026, len, 0.0012), 0.0024, 0.0005, "x");
const buttons = union(
  button(0.014).move(W / 2, 0.03, 0),
  button(0.009).move(-W / 2, 0.038, 0),
  button(0.009).move(-W / 2, 0.024, 0),
);
const bump = extrude(roundRect(0.031, 0.031, 0.008), 0.0018, 0.0006).move(-0.0165, 0.052, back - 0.0005);
const lens = (x: number, y: number) =>
  cylinder(0.0062, 0.0016, 0.0004).rotate(90, 0, 0).move(x, y, back - 0.0017).material(frame);

const body = union(slab, buttons, bump, lens(-0.009, 0.0595), lens(-0.009, 0.0445), lens(-0.024, 0.052))
  .material(frame)
  // Front: black glass all over, the lit screen inside it.
  .paint(extrude(roundRect(W - 0.0016, H - 0.0016, 0.0103), 0.002).move(0, 0, front).material(bezel))
  .paint(extrude(roundRect(W - 0.0055, H - 0.0055, 0.0088), 0.002).move(0, 0, front).material(screen))
  // Back: colored glass, the logo printed on it.
  .paint(extrude(roundRect(W - 0.0016, H - 0.0016, 0.0103), 0.002).move(0, 0, back).material(backGlass))
  .paint(f.text("NOVA", { height: 0.0045 }).flip("x").shape(0.002).move(0, -0.03, back).material(silver))
  // Lens glass in each ring.
  .paint(cylinder(0.0042, 0.003).rotate(90, 0, 0).move(-0.009, 0.0595, back - 0.0025).material(lensGlass))
  .paint(cylinder(0.0042, 0.003).rotate(90, 0, 0).move(-0.009, 0.0445, back - 0.0025).material(lensGlass))
  .paint(cylinder(0.0042, 0.003).rotate(90, 0, 0).move(-0.024, 0.052, back - 0.0025).material(lensGlass));

export default scene(object("phone", body).voxelSize(0.0004)).settings({ textures: true });
