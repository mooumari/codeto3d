// An old canvas rucksack: orange canvas, brown leather straps with brass buckles,
// a striped bedroll strapped on top and a coil of rope hung on its side.
import {
  box, curve, cylinder, drawing, edges, extrude, facing, height, intersect, material,
  noise, object, scene, smoothSubtract, smoothUnion, subtract, torus, union,
} from "codeto3d";

// ---------- materials ----------
const canvas = material({
  name: "canvas",
  color: "#d4702a",
  roughness: 0.85,
  pattern: { kind: "fabric", color2: "#b85a1c", scale: 0.0025, bump: 0.6 },
  wear: { color: "#eaa868", roughness: 0.9, width: 0.012, amount: 0.55, chips: 0 },
  dirt: { color: "#5a3418", width: 0.015, amount: 0.7 },
  layers: [
    { name: "fade", color: "#e8a060", opacity: 0.35, mask: facing([0, 1, 0], { angle: 50 }).and(noise({ scale: 0.06, amount: 0.6 })) },
    { name: "blotches", color: "#b0541a", opacity: 0.45, mask: noise({ scale: 0.07, amount: 0.45, softness: 0.8 }) },
    { name: "grime", color: "#8a5a3a", blend: "multiply", opacity: 0.6, mask: height(0.07, 0) },
  ],
});
const leather = material({
  name: "leather",
  color: "#6e3a1e",
  roughness: 0.55,
  pattern: { kind: "grain", color2: "#552a14", scale: 0.003, bump: 0.5 },
  wear: { color: "#9a6038", width: 0.004, amount: 0.6, chips: 0 },
  dirt: { color: "#2e180a", width: 0.008, amount: 0.5 },
});
const brass = material({
  name: "brass",
  color: "#c9a04a",
  metallic: 1,
  roughness: 0.35,
  dirt: { color: "#4a3a1a", width: 0.004, amount: 0.6 },
});
const cream = material({
  name: "roll_cream",
  color: "#e6d6b8",
  roughness: 0.9,
  pattern: { kind: "fabric", color2: "#cbb894", scale: 0.003, bump: 0.7 },
  dirt: { width: 0.01, amount: 0.5 },
});
const red = material({
  name: "roll_red",
  color: "#a8363c",
  roughness: 0.9,
  pattern: { kind: "fabric", color2: "#86262c", scale: 0.003, bump: 0.7 },
  dirt: { width: 0.01, amount: 0.5 },
});
const rope = material({
  name: "rope",
  color: "#c9b083",
  roughness: 0.95,
  pattern: { kind: "fabric", color2: "#8e7550", scale: 0.0035, bump: 1.2 },
  dirt: { width: 0.01, amount: 0.6 },
});
const seamPaint = material({ name: "seam", color: "#a5521c", roughness: 0.9 });

// ---------- sizes ----------
const W = 0.34, H = 0.48, D = 0.2; // main bag
const FRONT = D / 2;               // front face z
const STRAP_X = 0.085;             // the two front straps
const STRAP_W = 0.034;
const FLAP_Y = 0.33;               // the flap's bottom edge

// ---------- the bag ----------
const bagCore = smoothUnion(
  0.05,
  box([W, H, D], 0.045).move(0, H / 2, 0),
  box([W + 0.012, 0.12, D + 0.012], 0.05).move(0, 0.07, 0), // the bottom sags out a little
);

// Big top flap: a skin over the top and down the front to y = 0.30.
const flapSkin = bagCore.round(0.011).shell(0.012);
const flap = intersect(
  flapSkin,
  union(
    box([0.5, 0.2, 0.5]).move(0, H - 0.02 + 0.1, 0),               // over the top
    box([0.5, 0.2, 0.2]).move(0, FLAP_Y + 0.1, FRONT + 0.065),               // down the front
  ),
  box([W + 0.016, 1, 1]).move(0, 0.5, 0),
);

// Side pockets (built on +X, mirrored to -X).
const pocketBox = box([0.06, 0.17, 0.15], 0.022).move(0.198, 0.14, 0.012);
const pocketFlap = intersect(
  pocketBox.round(0.005).shell(0.007),
  union(
    box([0.2, 0.1, 0.3]).move(0.2, 0.205 + 0.05, 0),               // over its top
    box([0.1, 0.1, 0.3]).move(0.2 + 0.05 + 0.02, 0.165 + 0.05, 0), // down its outer face
  ),
);
const pockets = union(pocketBox, pocketFlap).mirror("x");

// Stitched seams: thin painted lines.
const seams = union(
  box([1, 0.003, 1]).move(0, 0.045, 0),                               // round the bottom
  box([1, 0.003, 0.4]).move(0, FLAP_Y + 0.012, 0.1),                           // along the flap edge
).material(seamPaint);

const bag = union(bagCore.displace(0.0015, 18, 3), flap, pockets).material(canvas).paint(seams);

// ---------- leather ----------
// Pointed strap outline (x, y), for the lower straps.
const strapTip = (w: number, top: number, bottom: number): [number, number][] => [
  [-w / 2, top], [w / 2, top], [w / 2, bottom + w * 0.6], [0, bottom], [-w / 2, bottom + w * 0.6],
];

// Upper strap: wraps the flap's top front corner, down to the flap edge.
const upperStrap = (x: number) => intersect(
  bagCore.round(0.0205).shell(0.0055),
  box([STRAP_W, 0.25, 0.2]).move(x, FLAP_Y + 0.125, 0.06),
  box([0.1, 1, 0.3]).move(x, 0.5, 0.15 - 0.03),
);
// Lower strap: flat on the bag's front, pointed end.
const lowerStrap = (x: number) =>
  extrude(strapTip(STRAP_W, FLAP_Y + 0.03, 0.085), 0.005, 0.001).move(x, 0, FRONT + 0.0025);
// Short keeper loops across the straps.
const keeper = (x: number, y: number, z: number) => box([STRAP_W + 0.012, 0.016, 0.006], 0.002).move(x, y, z);

// The bedroll.
const ROLL_R = 0.074, ROLL_L = 0.47;
const ROLL_Y = H + ROLL_R - 0.002, ROLL_Z = -0.01;
// Ring straps round the roll.
const ring = (x: number) => subtract(
  cylinder(ROLL_R + 0.002, STRAP_W, 0.0015),
  cylinder(ROLL_R - 0.005, STRAP_W + 0.02),
).rotate(0, 0, 90).move(x, ROLL_Y, ROLL_Z);
// From the ring's front down onto the flap.
const link = (x: number) => box([STRAP_W, 0.07, 0.0055], 0.0015)
  .rotate(-28, 0, 0).move(x, ROLL_Y - 0.035, ROLL_Z + ROLL_R - 0.004);

// Pocket straps on each pocket's outer face (axis x: points are [z, y]).
const pocketStrap = extrude(
  strapTip(0.028, 0.212, 0.075).map(([a, b]) => [a + 0.012, b] as [number, number]),
  0.006, 0.001, "x",
).move(0.236, 0, 0);
const pocketCover = intersect(  // over the pocket flap's top edge
  pocketBox.round(0.012).shell(0.005),
  box([0.1, 0.06, 0.028]).move(0.22, 0.2, 0.012),
);

// Shoulder straps on the back (axis x: points are [z, y]).
const shoulderOutline: [number, number][] = [
  [-0.09, 0.47], [-0.122, 0.43], [-0.14, 0.32], [-0.137, 0.19], [-0.12, 0.10], [-0.09, 0.06],
  [-0.09, 0.08], [-0.106, 0.11], [-0.122, 0.19], [-0.125, 0.32], [-0.108, 0.42], [-0.09, 0.445],
];
const shoulder = (x: number) => extrude(curve(shoulderOutline, { step: 6 }), 0.055, 0.0015, "x").move(x, 0, 0);
const grabLoop = torus(0.03, 0.006, 180).rotate(-90, 0, 0).rotate(0, 90, 0).scale([1, 0.7, 1]).move(0, H + 0.005, -0.08);

// Rope hanger: a leather loop on the -X side.
const ROPE_X = -0.232, ROPE_Y = 0.345, ROPE_Z = 0.0;
const hanger = union(
  box([0.006, 0.07, 0.024], 0.002).move(-0.172, 0.43, ROPE_Z),
  torus(0.02, 0.005, 200).rotate(0, 0, 90).rotate(0, 0, 0).move(-0.19, 0.42, ROPE_Z),
);

const leatherParts = union(
  upperStrap(STRAP_X), upperStrap(-STRAP_X),
  lowerStrap(STRAP_X), lowerStrap(-STRAP_X),
  keeper(STRAP_X, FLAP_Y + 0.05, FRONT + 0.0215), keeper(-STRAP_X, FLAP_Y + 0.05, FRONT + 0.0215),
  keeper(STRAP_X, 0.185, FRONT + 0.007), keeper(-STRAP_X, 0.185, FRONT + 0.007),
  ring(STRAP_X), ring(-STRAP_X), link(STRAP_X), link(-STRAP_X),
  pocketStrap.mirror("x"), pocketCover.mirror("x"),
  shoulder(0.085), shoulder(-0.085), grabLoop,
).material(leather);

// ---------- brass buckles ----------
const buckle = (w: number, h: number) => union(
  subtract(box([w, h, 0.005], 0.002), box([w - 0.009, h - 0.009, 0.02])),
  cylinder(0.0022, w - 0.004).rotate(0, 0, 90),                  // the bar
  box([0.003, h * 0.55, 0.003], 0.0012).move(0, -h * 0.12, 0.002), // the tongue
);
const frontBuckle = buckle(STRAP_W + 0.012, 0.034);
const buckles = union(
  frontBuckle.move(STRAP_X, 0.23, FRONT + 0.008),
  frontBuckle.move(-STRAP_X, 0.23, FRONT + 0.008),
  frontBuckle.rotate(-28, 0, 0).move(STRAP_X, ROLL_Y - 0.03, ROLL_Z + ROLL_R + 0.004),
  frontBuckle.rotate(-28, 0, 0).move(-STRAP_X, ROLL_Y - 0.03, ROLL_Z + ROLL_R + 0.004),
  buckle(0.038, 0.03).rotate(0, 90, 0).move(0.241, 0.15, 0.012).mirror("x"),
).material(brass);

// ---------- bedroll ----------
const rollBody = smoothSubtract(
  0.012,
  cylinder(ROLL_R, ROLL_L, 0.03).rotate(0, 0, 90),
  // squeezed where the straps hold it
  subtract(cylinder(0.2, STRAP_W + 0.004), cylinder(ROLL_R - 0.006, 0.1)).rotate(0, 0, 90).move(STRAP_X, 0, 0),
  subtract(cylinder(0.2, STRAP_W + 0.004), cylinder(ROLL_R - 0.006, 0.1)).rotate(0, 0, 90).move(-STRAP_X, 0, 0),
);
const STRIPE = 0.052;
const stripes = box([STRIPE * 0.55, 0.4, 0.4]).repeat([STRIPE, 1, 1], [9, 1, 1]).material(red);
// Rolled-up ends: a spiral of the red side seen on each end.
const endSpiral = drawing().spiral([0, 0], ROLL_R - 0.012, 4.5, 0.0045, { inner: 0.004 });
const endCap = (s: number) => box([0.02, 0.3, 0.3]).move(s * (ROLL_L / 2), 0, 0).material(cream);
const endArt = (s: number) => endSpiral.shape(0.02, "x").move(s * (ROLL_L / 2), 0, 0).material(red);
const roll = rollBody.material(cream)
  .paint(stripes)
  .paint(endCap(1)).paint(endCap(-1))
  .paint(endArt(1)).paint(endArt(-1));

// ---------- rope coil ----------
const ropeR = 0.009;
const loops: ReturnType<typeof torus>[] = [];
for (let i = 0; i < 7; i++) {
  const t = i - 3;
  loops.push(
    torus(0.09 + i * 0.002, ropeR).scale([1, 1, 1])
      .rotate(0, 0, 90)                 // ring stands up, facing X
      .scale([1, 1.25, 0.78])           // taller than deep
      .rotate(t * 2.5, 0, 0)
      .move(t * 0.0105, -0.01 * Math.abs(t), 0),
  );
}
// Binding turns around the bundle at its top.
const binding = union(
  ...[-1, 0, 1].map((k) => torus(0.042, 0.0075).rotate(90, 0, 0).scale([1, 0.7, 1]).move(0, 0.112, k * 0.016)),
);
const ropeCoil = union(...loops, binding).move(ROPE_X, ROPE_Y, ROPE_Z);

export default scene(
  object("bag", bag),
  object("straps", leatherParts).pieces(11).setInto("bag", "bedroll"),
  object("buckles", buckles).pieces(6).setInto("straps"),
  object("bedroll", roll).position(0, ROLL_Y, ROLL_Z).setInto("bag"),
  object("rope", ropeCoil.material(rope)).setInto("bag", "straps", "bedroll"),
).settings({ voxelSize: 0.0025 });
