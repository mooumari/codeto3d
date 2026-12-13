// A black lacquered tea tin: gold scrolls painted on its front, a brass lid with an
// engraved star. The scrolls are one `drawing()`: lines, spirals, leaves and dots in
// 2D, mirrored, then painted where they cross the tin's front face.
import { box, cylinder, drawing, material, object, roundRect, scene, subtract } from "codeto3d";

const lacquer = material({ color: "#111214", roughness: 0.25, wear: { color: "#5a4632", width: 0.002, amount: 0.3 } });
const gold = material({ color: "#d4a53a", metallic: 1, roughness: 0.3 });
const brass = material({ color: "#c9a25a", metallic: 1, roughness: 0.35 });

const W = 0.12;
const H = 0.16;
const front = 0.045; // the front face, z

// One half of the scroll: a stem with a curl at each end, leaves and a dot.
const half = drawing()
  .line([[0, 0], [0.012, 0.008], [0.026, 0.004], [0.036, -0.006]], 0.0022, { smooth: true, widthEnd: 0.0012 })
  .spiral([0.039, -0.002], 0.006, 1.4, 0.0012, { start: 200, clockwise: true })
  .line([[0.012, 0.008], [0.016, 0.017], [0.024, 0.02]], 0.0014, { smooth: true, widthEnd: 0.0008 })
  .spiral([0.026, 0.0165], 0.0035, 1.2, 0.0008, { start: 120, clockwise: true })
  .leaf([0.008, 0.007], [0.004, 0.019], 0.005)
  .leaf([0.02, 0.006], [0.026, -0.006], 0.004)
  .dot([0.031, 0.012], 0.0025);
const scroll = half.add(half.flip("x")).add(drawing().leaf([0, -0.002], [0, 0.016], 0.007));

const art = drawing()
  .add(scroll.move(0, 0.035))
  .add(scroll.flip("y").scale(0.8).move(0, -0.045))
  // a thin frame line just inside the edges, and a diamond in the middle
  .line(roundRect(0.1, 0.14, 0.008), 0.0012, { closed: true })
  .fill([[0, -0.016], [0.006, -0.005], [0, 0.006], [-0.006, -0.005]]);

const tin = box([W, H, 0.09], 0.004)
  .material(lacquer)
  .paint(art.shape(0.004).move(0, 0, front).material(gold));

// The lid: a brass disc-topped cap with a five-pointed star engraved into the top.
const star = drawing().line(
  [0, 1, 2, 3, 4, 5].map((k) => {
    const a = Math.PI / 2 + (k * 4 * Math.PI) / 5;
    return [0.025 * Math.cos(a), 0.025 * Math.sin(a)] as [number, number];
  }),
  0.0025,
);
const lidTop = H / 2 + 0.012;
const lid = subtract(
  cylinder(0.035, 0.024, 0.003).move(0, H / 2, 0),
  star.shape(0.003, "y").move(0, lidTop, 0),
).material(brass);

export default scene(object("tin", tin).voxelSize(0.0015), object("lid", lid).voxelSize(0.0015));
