// Clean product: over-ear headphones. Tests curved bands, soft cushions next to hard
// plastic, metal sliders, and two sides that must mirror.
import { capsule, cylinder, material, object, scene, torus, union } from "codeto3d";

const plastic = material({ name: "plastic", color: "#1e2024", roughness: 0.45 });
const leather = material({
  name: "leather",
  color: "#2b2b30",
  roughness: 0.6,
  pattern: { kind: "grain", scale: 0.002, bump: 0.5 },
});
const metal = material({ name: "steel", color: "#b9bcc2", metallic: 1, roughness: 0.25 });
const accent = material({ name: "accent", color: "#c9a46c", metallic: 1, roughness: 0.3 });

const R = 0.088; // band radius

// Headband: an arch over the top, a padded strip under it.
const band = torus(R, 0.006, 160).rotate(-90, 0, 0).scale([1, 1, 2.6]).material(plastic);
const pad = torus(R - 0.009, 0.0075, 120).rotate(-90, 0, 0).scale([1, 1, 2.8]).material(leather);

// One side (+X); the other side is a mirror copy.
const bandEnd = [R * Math.cos((10 * Math.PI) / 180), R * Math.sin((10 * Math.PI) / 180), 0] as const;
const cupX = 0.093;
const cupY = -0.07;
const slider = capsule([bandEnd[0], bandEnd[1], 0], [cupX, cupY + 0.044, 0], 0.0028).material(metal);
const yoke = torus(0.046, 0.0032, 150).rotate(0, 0, 90).rotate(0, 0, 0).move(cupX + 0.004, cupY, 0).material(metal);
const cup = cylinder(0.04, 0.026, 0.008)
  .rotate(0, 0, 90)
  .scale([1, 1.15, 0.95])
  .move(cupX + 0.004, cupY, 0)
  .material(plastic)
  .paint(cylinder(0.018, 0.004).rotate(0, 0, 90).move(cupX + 0.017, cupY, 0).material(accent));
const cushion = torus(0.031, 0.011)
  .rotate(0, 0, 90)
  .scale([1, 1.15, 0.95])
  .move(cupX - 0.014, cupY, 0)
  .material(leather);
const side = union(slider, yoke, cup, cushion);

export default scene(
  object("headphones", union(band, pad, side, side.mirror("x"))).voxelSize(0.0008),
);
