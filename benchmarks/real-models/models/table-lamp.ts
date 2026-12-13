// Home decor: a table lamp. Tests a smooth lathe shape (glossy ceramic), a thin open fabric
// shade, brass parts and a glowing bulb seen through the shade's opening.
import { cone, cylinder, material, object, revolve, scene, sphere, torus, tube, union } from "codeto3d";

const ceramic = material({ name: "ceramic", color: "#2f6f73", roughness: 0.12 });
const brass = material({ name: "brass", color: "#c59a4a", metallic: 1, roughness: 0.28 });
const linen = material({
  name: "linen",
  color: "#efe6d2",
  roughness: 0.9,
  pattern: { kind: "fabric", scale: 0.0025, bump: 0.4 },
});
const bulb = material({ name: "bulb", color: "#fff4d6", emissive: "#ffe2a8", emissiveStrength: 1 });

const base = revolve(
  [
    [0, 0],
    [0.068, 0],
    [0.074, 0.008],
    [0.062, 0.05],
    [0.078, 0.12],
    [0.05, 0.18],
    [0.02, 0.205],
    [0.016, 0.215],
    [0, 0.215],
  ],
  { smooth: true },
).material(ceramic);

const stem = union(
  cylinder(0.007, 0.12).move(0, 0.27, 0),
  cylinder(0.016, 0.008, 0.002).move(0, 0.215, 0),
  cylinder(0.014, 0.03, 0.003).move(0, 0.345, 0), // socket
  torus(0.075, 0.0022).move(0, 0.47, 0), // shade ring
  tube([[0, 0.36, 0], [0.075, 0.47, 0]], 0.002),
  tube([[0, 0.36, 0], [-0.075, 0.47, 0]], 0.002),
).material(brass);

const shadeH = 0.2;
const shade = cone(0.16, 0.1, shadeH)
  .shell(0.0025)
  .slice([0, 1, 0], shadeH / 2 - 0.005)
  .slice([0, -1, 0], shadeH / 2 - 0.005)
  .move(0, 0.4, 0)
  .material(linen);

export default scene(
  object("lamp", union(base, stem)).voxelSize(0.0015).add(
    object("shade", shade).voxelSize(0.0012),
    object("bulb", sphere(0.03).scale([1, 1.25, 1])).position(0, 0.39, 0).material(bulb),
  ),
);
