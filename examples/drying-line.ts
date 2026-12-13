// Fish hung to dry on a sagging line, and lanterns on a second line: each is
// hung with `alongRope` / `onRope`, so it follows the rope's sag (no
// hand-drawn curve). Each fish hangs head down from a short string.
import { alongRope, box, capsule, cylinder, ellipsoid, material, object, scene, smoothUnion, sphere, union } from "codeto3d";

const wood = material({ name: "wood", color: "#6b4a2e", roughness: 0.8, pattern: { kind: "wood", scale: 0.01 } });
const twine = material({ name: "twine", color: "#c9b48a", roughness: 0.95 });
const fishSkin = material({ name: "fish", color: "#8c97a0", roughness: 0.4, metallic: 0.2, pattern: { kind: "scales", scale: 0.008, color2: "#4d5862" } });
const paper = material({ name: "paper", color: "#e0582c", roughness: 0.7, emissive: "#ff7a30", emissiveStrength: 0.6 });

// A fish hanging head down: its top is the string's end.
const fish = union(
  capsule([0, 0, 0], [0, -0.05, 0], 0.0015).material(twine),
  smoothUnion(
    0.012,
    // Tail fin (tied on), a narrow tail, then the body, head down.
    ellipsoid([0.032, 0.016, 0.003]).move(0, -0.055, 0),
    capsule([0, -0.06, 0], [0, -0.1, 0], 0.008),
    ellipsoid([0.026, 0.085, 0.011]).move(0, -0.16, 0),
  ).material(fishSkin),
);
const lantern = union(
  cylinder(0.004, 0.03).move(0, -0.015, 0).material(twine),
  sphere(0.07).scale([1, 0.85, 1]).move(0, -0.09, 0).material(paper),
);

// A post with an arm reaching back for the lantern line.
const post = (name: string, x: number) =>
  object(name, union(box([0.1, 2.0, 0.1], 0.01).move(x, 1.0, 0), box([0.06, 0.06, 0.34], 0.01).move(x, 1.95, -0.16))).material(wood);

export default scene(
  post("post_l", -1.6),
  post("post_r", 1.6),
  object("line_fish").rope({ from: [-1.55, 1.85, 0], to: [1.55, 1.85, 0], slack: 1.04, radius: 0.004 }).material(twine),
  object("line_lanterns").rope({ from: [-1.55, 1.98, -0.3], to: [1.55, 1.98, -0.3], slack: 1.01, radius: 0.004 }).material(twine),
  ...alongRope("line_fish", 9, (i) => object(`fish_${i}`, fish.scale(1.6).rotate(0, (i % 3) * 25 - 25, 0))),
  ...alongRope("line_lanterns", 4, (i) => object(`lantern_${i}`, lantern)),
  object("ground", box([4, 0.05, 1.5]).move(0, -0.025, 0)).material({ color: "#7b6a4a", roughness: 1 }),
);
