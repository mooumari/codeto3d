// Organic: a leafy plant in a terracotta pot. Tests thin curved leaves, many stems,
// random placement, and a rough clay pot with soil on top.
import { cylinder, ellipsoid, material, object, random, revolve, scene, tube, union, box } from "codeto3d";

const clay = material({
  name: "terracotta",
  color: "#b9683f",
  roughness: 0.85,
  pattern: { kind: "grain", scale: 0.004, bump: 0.5 },
});
const soil = material({
  name: "soil",
  color: "#3b2a1e",
  roughness: 1,
  pattern: { kind: "stone", scale: 0.006, color2: "#24190f" },
});
const leafGreen = material({ name: "leaf", color: "#2f7a36", roughness: 0.45 });
const vein = material({ name: "vein", color: "#7fb069", roughness: 0.5 });
const stemGreen = material({ name: "stem", color: "#4f8a3a", roughness: 0.6 });

const potTop = 0.2;
const soilY = 0.185;
const pot = revolve([
  [0, 0],
  [0.083, 0],
  [0.104, 0.165],
  [0.122, 0.168],
  [0.122, potTop],
  [0.11, potTop],
  [0.11, soilY],
  [0, soilY],
])
  .material(clay)
  .paint(cylinder(0.1095, 0.01).move(0, soilY, 0).material(soil));
const saucer = union(cylinder(0.12, 0.012, 0.003)).move(0, 0.006, 0);

// A leaf: a thin oval along +X with a lighter middle vein, arched, then aimed out and up.
const leafShape = (len: number, width: number) =>
  ellipsoid([len / 2, 0.0028, width / 2])
    .material(leafGreen)
    .paint(box([len, 0.02, 0.003]).material(vein))
    .bend(70)
    .move(len / 2, 0, 0);

const rnd = random(11);
const leaves = [];
const stems = [];
for (let i = 0; i < 11; i++) {
  const yaw = (i / 11) * 360 + rnd(-12, 12);
  const a = (yaw * Math.PI) / 180;
  const h = rnd(0.12, 0.3);
  const reach = rnd(0.02, 0.06);
  const top: [number, number, number] = [Math.cos(a) * reach, soilY + h, -Math.sin(a) * reach];
  stems.push(
    tube(
      [
        [0, soilY - 0.005, 0],
        [Math.cos(a) * reach * 0.4, soilY + h * 0.6, -Math.sin(a) * reach * 0.4],
        top,
      ],
      0.0035,
      { smooth: true, radiusEnd: 0.0025 },
    ),
  );
  const len = rnd(0.13, 0.19);
  // The arch drops the leaf's base by about this much; lift it back so the base sits a
  // little into the stem's tip and the two stay joined.
  const drop = ((len / 2) ** 2 * ((70 * Math.PI) / 180)) / 2;
  leaves.push(
    leafShape(len, len * 0.42).move(-0.006, drop, 0).rotate(0, 0, rnd(15, 40)).rotate(0, yaw, 0).move(...top),
  );
}

export default scene(
  object("pot", pot).voxelSize(0.0015).add(
    object("saucer", saucer).material(clay).voxelSize(0.0015),
    object("plant", union(union(...stems).material(stemGreen), ...leaves)).voxelSize(0.001),
  ),
);
