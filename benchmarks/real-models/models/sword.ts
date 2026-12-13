// Fantasy prop: a longsword standing on its pommel. Tests a long blade with truly sharp
// edges (a diamond cross-section), a wrapped leather grip, a brass guard and a gem.
import { box, cylinder, extrude, helix, material, object, scene, sphere, torus, union, intersect } from "codeto3d";

const steel = material({
  name: "steel",
  color: "#d4d8de",
  metallic: 1,
  roughness: 0.18,
  pattern: { kind: "brushed", axis: "y", scale: 0.0012, bump: 0.3 },
});
const brass = material({ name: "brass", color: "#b98d3e", metallic: 1, roughness: 0.3 });
const leather = material({
  name: "leather",
  color: "#4a2c1a",
  roughness: 0.7,
  pattern: { kind: "grain", scale: 0.0015, bump: 0.6 },
});
const ruby = material({ name: "ruby", color: "#9b0f2a", roughness: 0.05 });

// Blade: the outline seen from the front, cut to a diamond cross-section by two slabs.
const outline = extrude(
  [
    [-0.024, 0],
    [0.024, 0],
    [0.021, 0.62],
    [0, 0.7],
    [-0.021, 0.62],
  ],
  0.02,
);
const halfThick = 0.0028;
const angle = (Math.atan(halfThick / 0.024) * 180) / Math.PI;
const blade = intersect(
  outline,
  box([0.3, 2, 2 * halfThick]).rotate(0, angle, 0),
  box([0.3, 2, 2 * halfThick]).rotate(0, -angle, 0),
)
  .move(0, 0.006, 0)
  .material(steel)
  // A darker fuller line down the middle.
  .paint(box([0.006, 0.5, 0.02]).move(0, 0.3, 0).material(material({ name: "fuller", color: "#9ea4ad", metallic: 1, roughness: 0.35 })));

const guard = union(
  box([0.17, 0.018, 0.026], 0.005),
  torus(0.012, 0.0045, 220).rotate(90, 0, 0).rotate(0, 0, 90).move(0.088, 0.008, 0),
  torus(0.012, 0.0045, 220).rotate(90, 0, 0).rotate(0, 0, -90).move(-0.088, 0.008, 0),
)
  .material(brass)
  .paint(sphere(0.008).move(0, 0, 0.013).material(ruby));
const gem = sphere(0.0075).scale([1, 1, 0.6]).move(0, 0, 0.0125).material(ruby);

const gripLen = 0.13;
const grip = union(
  cylinder(0.0135, gripLen, 0.003).move(0, -gripLen / 2 - 0.009, 0),
  helix(0.0136, 0.011, gripLen / 0.011 - 0.5, 0.0024).move(0, -gripLen - 0.006, 0),
).material(leather);

const pommel = union(
  sphere(0.022).scale([1, 0.85, 0.7]).move(0, -gripLen - 0.03, 0),
  cylinder(0.011, 0.01, 0.002).move(0, -gripLen - 0.012, 0),
).material(brass);

export default scene(
  object("sword", union(blade, guard, gem, grip, pommel)).position(0, gripLen + 0.05, 0).voxelSize(0.0008),
).settings({ textures: true });
