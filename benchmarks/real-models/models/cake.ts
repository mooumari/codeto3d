// Food: a strawberry cake with a slice cut out, on a plate. Tests soft glossy frosting with
// drips, cut faces that show inner layers, and many small repeated toppings.
import { capsule, cone, cylinder, material, object, random, scene, sphere, subtract, union, wedge } from "codeto3d";

const frosting = material({ name: "frosting", color: "#f7d7de", roughness: 0.25 });
const sponge = material({
  name: "sponge",
  color: "#e9c88c",
  roughness: 0.9,
  pattern: { kind: "grain", scale: 0.0015, bump: 1, color2: "#d7ad66" },
});
const cream = material({ name: "cream", color: "#fbf5ea", roughness: 0.5 });
const jam = material({ name: "jam", color: "#b0162b", roughness: 0.2 });
const berry = material({ name: "strawberry", color: "#d3172c", roughness: 0.3 });
const leaf = material({ name: "leaf", color: "#3d8a2e", roughness: 0.6 });
const porcelain = material({ name: "porcelain", color: "#fbfbf8", roughness: 0.15 });

const R = 0.11;
const H = 0.09;
const cutStart = -105; // the eaten slice faces the front, a little to the right
const cutDeg = 40;
const cut = wedge(cutDeg, 0.3, 0.3).rotate(0, cutStart + 90 + cutDeg / 2, 0);

// Drips of frosting over the rim, of random length, none where the slice is gone.
const rnd = random(7);
const drips = [];
for (let i = 0; i < 26; i++) {
  const a = (i / 26) * 2 * Math.PI + rnd(-0.05, 0.05);
  const len = rnd(0.012, 0.035);
  const x = Math.cos(a) * (R + 0.002);
  const z = Math.sin(a) * (R + 0.002);
  drips.push(capsule([x, H / 2 - 0.004, z], [x, H / 2 - len, z], 0.0045, 0.0055));
}

const whole = union(cylinder(R, H, 0.008), ...drips).material(frosting);
const inside = cylinder(R - 0.005, H - 0.012);
const cake = subtract(whole, cut)
  .paint(inside.material(sponge))
  .paint(cylinder(R - 0.005, 0.009).move(0, 0.006, 0).material(cream))
  .paint(cylinder(R - 0.005, 0.004).move(0, 0.006, 0).material(jam))
  .paint(cylinder(R - 0.005, 0.008).move(0, -0.022, 0).material(cream));

// Strawberries on top, around the rim and one in the middle.
// Tip up, green leaves where it sits on the frosting.
const strawberry = union(
  union(sphere(0.011).scale([1, 0.8, 1]), cone(0.0105, 0.0015, 0.02).move(0, 0.01, 0)).material(berry),
  cone(0.011, 0.004, 0.004).move(0, -0.008, 0).material(leaf),
);
const berries = [];
for (let i = 0; i < 9; i++) {
  const deg = (i / 9) * 360;
  const rel = ((deg - (cutStart + 90) + 360 + 180) % 360) - 180; // skip the gap
  if (Math.abs(rel - cutDeg / 2) < cutDeg / 2 + 12) continue;
  const a = (deg * Math.PI) / 180;
  berries.push(strawberry.rotate(0, deg * 1.7, 0).move(Math.cos(a) * 0.078, H / 2 + 0.012, Math.sin(a) * 0.078));
}
berries.push(strawberry.move(0, H / 2 + 0.012, 0));

const plate = union(
  cylinder(0.16, 0.008, 0.003),
  subtract(cylinder(0.165, 0.014, 0.004), cylinder(0.14, 0.02).move(0, 0.006, 0)),
).material(porcelain);

export default scene(
  object("plate", plate).voxelSize(0.0012).add(
    object("cake", cake).position(0, 0.004 + H / 2, 0).voxelSize(0.001),
    object("strawberries", union(...berries)).position(0, 0.004 + H / 2, 0).voxelSize(0.0007).pieces(berries.length),
  ),
).settings({ textures: true });
