// Kitchen: a stainless steel stovetop kettle. Tests a big smooth polished metal body
// (reflections show every bump), a tapered spout, a plastic handle and a lid seam.
import { cylinder, material, object, revolve, scene, sphere, subtract, tube, union } from "codeto3d";

const steel = material({
  name: "steel",
  color: "#d2d5da",
  metallic: 1,
  roughness: 0.14,
  pattern: { kind: "spun", axis: "y", scale: 0.0008, bump: 0.15 },
});
const black = material({ name: "handle", color: "#16171a", roughness: 0.5 });
const seam = material({ name: "seam", color: "#5c5f66", metallic: 1, roughness: 0.4 });

const body = revolve(
  [
    [0, 0],
    [0.088, 0],
    [0.1, 0.018],
    [0.104, 0.075],
    [0.092, 0.14],
    [0.062, 0.172],
    [0.058, 0.176],
    [0, 0.176],
  ],
  { smooth: true },
);

const spout = tube(
  [
    [0.085, 0.045, 0],
    [0.125, 0.07, 0],
    [0.155, 0.125, 0],
    [0.172, 0.165, 0],
  ],
  0.013,
  { radiusEnd: 0.0065, smooth: true },
);
const spoutHole = tube(
  [
    [0.15, 0.12, 0],
    [0.175, 0.175, 0],
  ],
  0.004,
);

const kettle = subtract(union(body, spout), spoutHole)
  .material(steel)
  .paint(subtract(cylinder(0.2, 0.0016), cylinder(0.045, 0.01)).move(0, 0.165, 0).material(seam));

const handle = union(
  tube(
    [
      [-0.03, 0.17, 0],
      [-0.06, 0.24, 0],
      [0.0, 0.265, 0],
      [0.06, 0.24, 0],
      [0.03, 0.17, 0],
    ],
    0.009,
    { smooth: true },
  ),
  sphere(0.016).scale([1, 0.7, 1]).move(0, 0.186, 0), // lid knob
);

export default scene(
  // The handle and the lid knob are two separate black parts.
  object("kettle", kettle).voxelSize(0.0008).add(object("handle", handle).material(black).voxelSize(0.0008).pieces(2)),
);
